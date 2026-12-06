//! Équipements génériques (capteurs, volets, portails, prises, compteurs...) et liaisons MQTT.
//!
//! Un équipement déclare des capacités et une configuration propres à son
//! type. Les équipements commandables passent par [`DeviceService`], qui
//! applique les protections (autorisation globale, anti-rebond, commande en
//! double, délai de confirmation) et ne considère une commande exécutée
//! qu'après un retour d'état cohérent.

pub mod climate;
pub mod gate;
pub mod shelly_http;
pub mod shutter;
pub mod switch;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use self::{
    climate::ClimateConfig,
    gate::{ControlMode, GateCommand, GateConfig},
    shelly_http::{ShellyHttpClient, ShellyHttpConfig},
    shutter::{PhysicalState, ShutterCapabilities, ShutterCommand, ShutterConfig, ShutterReport, ShutterTransport},
    switch::{SwitchCommand, SwitchConfig},
};
use crate::{
    error::{AppError, AppResult, Validator},
    events::{Category, NewEvent, Severity},
    mqtt::{
        InboundMessage, MqttHandle,
        diagnostics::{BindingResult, BindingResultStatus},
        topic::{topic_matches, validate_filter},
    },
    sensors::decoder::{DecoderConfig, validate_config},
    state::AppState,
};

pub const DEVICE_KINDS: [&str; 8] = [
    "sensor",
    "shutter",
    "switch",
    "garage_door",
    "gate",
    "climate",
    "energy_meter",
    "other",
];

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct DeviceRow {
    pub id: Uuid,
    pub room_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub capabilities: Value,
    pub config: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInput {
    pub name: String,
    #[serde(default)]
    pub room_id: Option<Uuid>,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub capabilities: Option<Value>,
    #[serde(default)]
    pub config: Option<Value>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BindingRow {
    pub id: Uuid,
    pub device_id: Uuid,
    pub topic: String,
    pub include_subtopics: bool,
    pub enabled: bool,
    pub decoder: Value,
    pub stale_after_seconds: i32,
    pub offline_after_seconds: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BindingInput {
    pub topic: String,
    #[serde(default)]
    pub include_subtopics: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub decoder: DecoderConfig,
    #[serde(default)]
    pub stale_after_seconds: Option<i32>,
    #[serde(default)]
    pub offline_after_seconds: Option<i32>,
}

fn object_or_empty(v: Option<Value>) -> Value {
    match v {
        Some(Value::Object(m)) => Value::Object(m),
        _ => json!({}),
    }
}

pub fn validate_device(input: &DeviceInput) -> AppResult<()> {
    let mut v = Validator::new();
    v.name("name", &input.name, 80);
    v.check(
        DEVICE_KINDS.contains(&input.kind.as_str()),
        "kind",
        "type d'équipement inconnu",
    );
    for (field, value) in [("capabilities", &input.capabilities), ("config", &input.config)] {
        v.check(
            value.as_ref().is_none_or(|x| x.is_object() || x.is_null()),
            field,
            "objet JSON attendu",
        );
        v.check(
            value.as_ref().is_none_or(|x| x.to_string().len() <= 16 * 1024),
            field,
            "configuration trop volumineuse",
        );
    }
    if input.kind == "shutter" {
        match serde_json::from_value::<ShutterConfig>(object_or_empty(input.config.clone())) {
            Ok(cfg) => {
                v.extend(shutter::validate(&cfg));
            }
            Err(e) => {
                v.add("config", format!("configuration de volet invalide : {e}"));
            }
        }
        if let Err(e) = serde_json::from_value::<ShutterCapabilities>(object_or_empty(input.capabilities.clone())) {
            v.add("capabilities", format!("capacités invalides : {e}"));
        }
    }
    if input.kind == "switch" {
        match serde_json::from_value::<SwitchConfig>(object_or_empty(input.config.clone())) {
            Ok(cfg) => {
                v.extend(switch::validate(&cfg));
            }
            Err(e) => {
                v.add("config", format!("configuration de prise invalide : {e}"));
            }
        }
    }
    if gate::is_gate_kind(&input.kind) {
        match serde_json::from_value::<GateConfig>(object_or_empty(input.config.clone())) {
            Ok(cfg) => {
                v.extend(gate::validate(&cfg));
            }
            Err(e) => {
                v.add("config", format!("configuration d'ouvrant invalide : {e}"));
            }
        }
    }
    if input.kind == climate::KIND {
        match serde_json::from_value::<ClimateConfig>(object_or_empty(input.config.clone())) {
            Ok(cfg) => {
                v.extend(climate::validate(&cfg));
            }
            Err(e) => {
                v.add("config", format!("configuration de climatiseur invalide : {e}"));
            }
        }
    }
    v.finish()
}

pub fn validate_binding(input: &BindingInput) -> AppResult<()> {
    let mut v = Validator::new();
    match validate_filter(input.topic.trim()) {
        Ok(()) => {
            v.check(
                !(input.include_subtopics && input.topic.contains('#')),
                "include_subtopics",
                "inutile avec un filtre contenant déjà #",
            );
        }
        Err(e) => {
            v.add("topic", e);
        }
    }
    v.extend(validate_config(&input.decoder));
    let stale = input.stale_after_seconds.unwrap_or(7200);
    let offline = input.offline_after_seconds.unwrap_or(stale * 3);
    v.check(
        (30..=7 * 86_400).contains(&stale),
        "stale_after_seconds",
        "entre 30 secondes et 7 jours",
    );
    v.check(
        offline >= stale && offline <= 30 * 86_400,
        "offline_after_seconds",
        "doit être ≥ au délai de fraîcheur (30 jours max.)",
    );
    v.finish()
}

const SELECT_DEVICE: &str =
    "SELECT id, room_id, name, kind, enabled, capabilities, config, created_at, updated_at FROM devices";
const SELECT_BINDING: &str = "SELECT id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds,
    offline_after_seconds, created_at, updated_at FROM mqtt_bindings";

pub async fn list_devices(
    db: &PgPool,
    room_id: Option<Uuid>,
    kind: Option<&str>,
) -> Result<Vec<DeviceRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "{SELECT_DEVICE} WHERE ($1::uuid IS NULL OR room_id = $1) AND ($2::text IS NULL OR kind = $2) ORDER BY name"
    ))
    .bind(room_id)
    .bind(kind)
    .fetch_all(db)
    .await
}

pub async fn get_device(db: &PgPool, id: Uuid) -> Result<Option<DeviceRow>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_DEVICE} WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn create_device(db: &PgPool, input: DeviceInput) -> AppResult<DeviceRow> {
    validate_device(&input)?;
    Ok(sqlx::query_as("INSERT INTO devices (id, room_id, name, kind, enabled, capabilities, config) VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING id, room_id, name, kind, enabled, capabilities, config, created_at, updated_at")
    .bind(Uuid::new_v4())
    .bind(input.room_id)
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.enabled)
    .bind(object_or_empty(input.capabilities))
    .bind(object_or_empty(input.config))
    .fetch_one(db)
    .await?)
}

/// Mise à jour : l'historique des mesures est conservé. Le type d'un
/// équipement ne peut pas être changé (il conditionne l'interprétation des
/// données existantes).
pub async fn update_device(db: &PgPool, id: Uuid, input: DeviceInput) -> AppResult<DeviceRow> {
    validate_device(&input)?;
    let current = get_device(db, id)
        .await?
        .ok_or_else(|| AppError::not_found("équipement"))?;
    if current.kind != input.kind {
        return Err(AppError::field(
            "kind",
            "le type d'un équipement existant ne peut pas être modifié",
        ));
    }
    Ok(sqlx::query_as(
        "UPDATE devices SET room_id = $2, name = $3, enabled = $4, capabilities = $5, config = $6, updated_at = now()
         WHERE id = $1 RETURNING id, room_id, name, kind, enabled, capabilities, config, created_at, updated_at",
    )
    .bind(id)
    .bind(input.room_id)
    .bind(input.name.trim())
    .bind(input.enabled)
    .bind(object_or_empty(input.capabilities))
    .bind(object_or_empty(input.config))
    .fetch_one(db)
    .await?)
}

pub async fn delete_device(db: &PgPool, id: Uuid) -> AppResult<()> {
    let result = sqlx::query("DELETE FROM devices WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("équipement"));
    }
    Ok(())
}

pub async fn list_bindings(db: &PgPool, device_id: Option<Uuid>) -> Result<Vec<BindingRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "{SELECT_BINDING} WHERE ($1::uuid IS NULL OR device_id = $1) ORDER BY created_at, id"
    ))
    .bind(device_id)
    .fetch_all(db)
    .await
}

pub async fn create_binding(db: &PgPool, device_id: Uuid, input: BindingInput) -> AppResult<BindingRow> {
    validate_binding(&input)?;
    get_device(db, device_id)
        .await?
        .ok_or_else(|| AppError::not_found("équipement"))?;
    let stale = input.stale_after_seconds.unwrap_or(7200);
    let offline = input.offline_after_seconds.unwrap_or(stale * 3);
    Ok(sqlx::query_as(
        "INSERT INTO mqtt_bindings (id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds, created_at, updated_at",
    )
    .bind(Uuid::new_v4())
    .bind(device_id)
    .bind(input.topic.trim())
    .bind(input.include_subtopics)
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.decoder).map_err(anyhow::Error::from)?)
    .bind(stale)
    .bind(offline)
    .fetch_one(db)
    .await?)
}

pub async fn update_binding(db: &PgPool, id: Uuid, input: BindingInput) -> AppResult<BindingRow> {
    validate_binding(&input)?;
    let stale = input.stale_after_seconds.unwrap_or(7200);
    let offline = input.offline_after_seconds.unwrap_or(stale * 3);
    sqlx::query_as(
        "UPDATE mqtt_bindings SET topic = $2, include_subtopics = $3, enabled = $4, decoder = $5,
            stale_after_seconds = $6, offline_after_seconds = $7, updated_at = now()
         WHERE id = $1
         RETURNING id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds, created_at, updated_at",
    )
    .bind(id)
    .bind(input.topic.trim())
    .bind(input.include_subtopics)
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.decoder).map_err(anyhow::Error::from)?)
    .bind(stale)
    .bind(offline)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("liaison MQTT"))
}

pub async fn delete_binding(db: &PgPool, id: Uuid) -> AppResult<()> {
    let result = sqlx::query("DELETE FROM mqtt_bindings WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("liaison MQTT"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Commandes
// ---------------------------------------------------------------------------

/// Émetteur de commandes physiques. Remplacé par un double de test dans les
/// tests automatisés : aucune commande n'atteint un équipement réel.
pub trait CommandPublisher: Send + Sync {
    fn publish<'a>(
        &'a self,
        topic: &'a str,
        payload: Vec<u8>,
        qos: u8,
        retain: bool,
    ) -> BoxFuture<'a, Result<(), String>>;
}

pub struct MqttCommandPublisher(pub MqttHandle);

impl CommandPublisher for MqttCommandPublisher {
    fn publish<'a>(
        &'a self,
        topic: &'a str,
        payload: Vec<u8>,
        qos: u8,
        retain: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.publish(topic, payload, qos, retain))
    }
}

/// Double de test : enregistre les publications sans rien envoyer.
#[derive(Default)]
pub struct RecordingPublisher {
    pub published: Mutex<Vec<(String, String)>>,
    pub fail_with: Mutex<Option<String>>,
}

impl CommandPublisher for RecordingPublisher {
    fn publish<'a>(
        &'a self,
        topic: &'a str,
        payload: Vec<u8>,
        _qos: u8,
        _retain: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if let Some(err) = self.fail_with.lock().expect("verrou").clone() {
                return Err(err);
            }
            self.published
                .lock()
                .expect("verrou")
                .push((topic.to_string(), String::from_utf8_lossy(&payload).into_owned()));
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct CommandRecord {
    pub id: Uuid,
    pub device_id: Uuid,
    pub command: String,
    pub value: Option<f64>,
    pub status: String,
    pub source: String,
    pub error: Option<String>,
    pub requested_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
    pub confirmed_at: Option<DateTime<Utc>>,
    /// Réglages demandés à un climatiseur (`command` = `climate`).
    pub details: Option<Value>,
}

/// Commande d'un équipement : volet, prise/interrupteur, porte de garage ou
/// portail. Sérialisée par son seul nom (`open`, `close`, `stop`,
/// `set_position`, `on`, `off`, `toggle`, `pulse`, `pedestrian`) : `open`,
/// `close` et `stop` se lisent comme des commandes de volet et valent aussi
/// pour les portails.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum DeviceCommand {
    Shutter(ShutterCommand),
    Switch(SwitchCommand),
    Gate(GateCommand),
}

impl DeviceCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shutter(c) => c.as_str(),
            Self::Switch(c) => c.as_str(),
            Self::Gate(c) => c.as_str(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Shutter(c) => c.label(),
            Self::Switch(c) => c.label(),
            Self::Gate(c) => c.label(),
        }
    }

    /// La commande vue par une porte de garage ou un portail.
    pub fn as_gate(self) -> Option<GateCommand> {
        match self {
            Self::Gate(c) => Some(c),
            Self::Shutter(ShutterCommand::Open) => Some(GateCommand::Open),
            Self::Shutter(ShutterCommand::Close) => Some(GateCommand::Close),
            Self::Shutter(ShutterCommand::Stop) => Some(GateCommand::Stop),
            _ => None,
        }
    }
}

impl From<ShutterCommand> for DeviceCommand {
    fn from(c: ShutterCommand) -> Self {
        Self::Shutter(c)
    }
}

impl From<SwitchCommand> for DeviceCommand {
    fn from(c: SwitchCommand) -> Self {
        Self::Switch(c)
    }
}

impl From<GateCommand> for DeviceCommand {
    fn from(c: GateCommand) -> Self {
        Self::Gate(c)
    }
}

/// Issue d'une commande groupée pour un volet.
#[derive(Debug, Clone, Serialize)]
pub struct GroupCommandResult {
    pub device_id: Uuid,
    pub name: String,
    /// Commande enregistrée (absente si elle a été refusée avant l'envoi).
    pub record: Option<CommandRecord>,
    /// Raison du refus ou de l'échec de l'envoi.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceStateView {
    pub device_id: Uuid,
    /// État d'un volet, d'une porte de garage ou d'un portail.
    pub state: Option<PhysicalState>,
    pub position: Option<f64>,
    /// État d'une prise ou d'un interrupteur (`true` : allumé).
    pub on: Option<bool>,
    pub reported_at: DateTime<Utc>,
}

/// Comportement propre au type d'équipement commandable.
#[derive(Debug, Clone)]
enum Controller {
    Shutter {
        caps: ShutterCapabilities,
        config: ShutterConfig,
    },
    Switch(SwitchConfig),
    Gate {
        /// `garage_door` ou `gate`.
        kind: String,
        config: GateConfig,
    },
}

#[derive(Debug, Clone)]
struct DeviceRuntime {
    id: Uuid,
    name: String,
    enabled: bool,
    controller: Controller,
}

impl DeviceRuntime {
    /// Module Shelly d'un volet piloté en HTTP.
    fn shelly_http(&self) -> Option<&ShellyHttpConfig> {
        match &self.controller {
            Controller::Shutter { config, .. } => config.shelly_http(),
            _ => None,
        }
    }

    fn shelly_http_mut(&mut self) -> Option<&mut ShellyHttpConfig> {
        match &mut self.controller {
            Controller::Shutter { config, .. } if config.transport == ShutterTransport::ShellyHttp => {
                Some(&mut config.shelly)
            }
            _ => None,
        }
    }

    /// Topics MQTT : aucun pour un volet piloté en HTTP, même si d'anciens
    /// topics restent dans sa configuration.
    fn state_topic(&self) -> Option<&str> {
        match &self.controller {
            Controller::Shutter { config, .. } if config.transport == ShutterTransport::ShellyHttp => None,
            Controller::Shutter { config, .. } => config.state_topic.as_deref(),
            Controller::Switch(config) => config.state_topic.as_deref(),
            Controller::Gate { config, .. } => config.state_topic.as_deref(),
        }
        .filter(|t| !t.is_empty())
    }

    fn command_topic(&self) -> Option<&str> {
        match &self.controller {
            Controller::Shutter { config, .. } if config.transport == ShutterTransport::ShellyHttp => None,
            Controller::Shutter { config, .. } => config.command_topic.as_deref(),
            Controller::Switch(config) => config.command_topic.as_deref(),
            Controller::Gate { config, .. } => config.command_topic.as_deref(),
        }
        .filter(|t| !t.is_empty())
    }

    /// Un retour d'état peut-il confirmer les commandes ?
    fn has_feedback(&self) -> bool {
        self.shelly_http().is_some() || self.state_topic().is_some()
    }

    /// Topic de l'ouverture piéton d'un portail, s'il diffère du topic de commande.
    fn pedestrian_topic(&self) -> Option<&str> {
        match &self.controller {
            Controller::Gate { config, .. } => config.pedestrian_topic.as_deref().filter(|t| !t.is_empty()),
            _ => None,
        }
    }

    /// QoS, retain, délai de confirmation (s) et intervalle minimal (ms).
    fn delivery(&self) -> (u8, bool, u32, u64) {
        match &self.controller {
            Controller::Shutter { config: c, .. } => (
                c.qos,
                c.retain,
                c.confirmation_timeout_seconds,
                c.min_command_interval_ms,
            ),
            Controller::Switch(c) => (
                c.qos,
                c.retain,
                c.confirmation_timeout_seconds,
                c.min_command_interval_ms,
            ),
            Controller::Gate { config: c, .. } => (
                c.qos,
                c.retain,
                c.confirmation_timeout_seconds,
                c.min_command_interval_ms,
            ),
        }
    }
}

/// Envoi d'une commande.
enum Dispatch {
    Mqtt { topic: String, payload: String },
    ShellyHttp { config: ShellyHttpConfig, path: String },
}

impl Dispatch {
    fn mqtt((topic, payload): (String, String)) -> Self {
        Self::Mqtt { topic, payload }
    }
}

/// Retour d'état interprété.
#[derive(Debug, Clone)]
enum Report {
    Shutter(ShutterReport),
    Switch(bool),
    Gate(PhysicalState),
}

#[derive(Debug, Clone)]
struct PendingCommand {
    id: Uuid,
    command: DeviceCommand,
    target: Option<f64>,
    /// État rapporté à l'envoi (confirmation d'une impulsion).
    baseline: Option<PhysicalState>,
    deadline: DateTime<Utc>,
}

type StateRow = (Uuid, Option<String>, Option<f64>, DateTime<Utc>);

/// Types d'équipements pilotés par [`DeviceService`].
const COMMANDABLE_KINDS: [&str; 4] = ["shutter", "switch", "garage_door", "gate"];

pub struct DeviceService {
    publisher: Arc<dyn CommandPublisher>,
    /// Requêtes vers les modules Shelly pilotés en HTTP.
    shelly: Arc<dyn ShellyHttpClient>,
    devices: RwLock<Vec<DeviceRuntime>>,
    pending: Mutex<HashMap<Uuid, PendingCommand>>,
    last_command: Mutex<HashMap<Uuid, Instant>>,
    states: RwLock<HashMap<Uuid, DeviceStateView>>,
    /// Suivi des volets pilotés en HTTP.
    links: Mutex<HashMap<Uuid, shelly_http::Link>>,
}

/// Colonnes d'une commande enregistrée ([`CommandRecord`]).
pub(crate) const COMMAND_COLUMNS: &str =
    "id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at, details";
const SELECT_COMMAND: &str = "SELECT id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at, details FROM device_commands";

impl DeviceService {
    pub fn new(publisher: Arc<dyn CommandPublisher>, shelly: Arc<dyn ShellyHttpClient>) -> Self {
        Self {
            publisher,
            shelly,
            devices: RwLock::new(Vec::new()),
            pending: Mutex::new(HashMap::new()),
            last_command: Mutex::new(HashMap::new()),
            states: RwLock::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
        }
    }

    /// Client des modules Shelly pilotés en HTTP (interrogation d'un module).
    pub fn shelly_client(&self) -> &dyn ShellyHttpClient {
        self.shelly.as_ref()
    }

    pub async fn reload(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        let rows = list_devices(db, None, None).await?;
        let devices = rows
            .into_iter()
            .filter(|d| COMMANDABLE_KINDS.contains(&d.kind.as_str()))
            .map(|d| DeviceRuntime {
                id: d.id,
                name: d.name,
                enabled: d.enabled,
                controller: match d.kind.as_str() {
                    "switch" => Controller::Switch(serde_json::from_value(d.config).unwrap_or_default()),
                    "shutter" => Controller::Shutter {
                        caps: serde_json::from_value(d.capabilities).unwrap_or_default(),
                        config: serde_json::from_value(d.config).unwrap_or_default(),
                    },
                    _ => Controller::Gate {
                        config: serde_json::from_value(d.config).unwrap_or_default(),
                        kind: d.kind,
                    },
                },
            })
            .collect();
        *self.devices.write().expect("verrou équipements") = devices;
        let states: Vec<StateRow> = sqlx::query_as("SELECT device_id, state, position, reported_at FROM device_states")
            .fetch_all(db)
            .await?;
        let mut map = self.states.write().expect("verrou états");
        for (device_id, state, position, reported_at) in states {
            let on = match state.as_deref() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            };
            let state = state.and_then(|s| serde_json::from_value(Value::String(s)).ok());
            map.insert(
                device_id,
                DeviceStateView {
                    device_id,
                    state,
                    position,
                    on,
                    reported_at,
                },
            );
        }
        Ok(())
    }

    pub fn state_topics(&self) -> Vec<String> {
        self.devices
            .read()
            .expect("verrou équipements")
            .iter()
            .filter(|d| d.enabled)
            .filter_map(|d| d.state_topic().map(str::to_string))
            .collect()
    }

    /// Un équipement commandable, même désactivé, utilise-t-il ce topic
    /// (commande, ou retour d'état correspondant) ?
    pub fn uses_topic(&self, topic: &str) -> bool {
        self.devices.read().expect("verrou équipements").iter().any(|d| {
            d.command_topic() == Some(topic)
                || d.pedestrian_topic() == Some(topic)
                || d.state_topic().is_some_and(|t| topic_matches(t, topic))
        })
    }

    pub fn state_of(&self, device_id: Uuid) -> Option<DeviceStateView> {
        self.states.read().expect("verrou états").get(&device_id).cloned()
    }

    /// Une porte de garage ou un portail est-il déjà dans l'état visé par
    /// `cmd` (ouvert pour « ouvrir », fermé pour « fermer ») d'après le
    /// dernier état rapporté ?
    pub fn gate_target_reached(&self, device_id: Uuid, cmd: DeviceCommand) -> bool {
        let target = match cmd.as_gate() {
            Some(GateCommand::Open) => PhysicalState::Open,
            Some(GateCommand::Close) => PhysicalState::Closed,
            _ => return false,
        };
        let is_gate = self
            .devices
            .read()
            .expect("verrou équipements")
            .iter()
            .any(|d| d.id == device_id && matches!(d.controller, Controller::Gate { .. }));
        is_gate && self.state_of(device_id).and_then(|s| s.state) == Some(target)
    }

    pub fn pending_command(&self, device_id: Uuid) -> Option<Uuid> {
        self.pending
            .lock()
            .expect("verrou commandes")
            .get(&device_id)
            .map(|p| p.id)
    }

    pub async fn send_command(
        &self,
        app: &AppState,
        device_id: Uuid,
        cmd: DeviceCommand,
        value: Option<f64>,
        source: &str,
    ) -> AppResult<CommandRecord> {
        if !app.settings.get().security.device_commands_enabled {
            return Err(AppError::Forbidden(
                "l'envoi de commandes aux équipements est désactivé (Configuration > Sécurité)".into(),
            ));
        }
        let device = self
            .devices
            .read()
            .expect("verrou équipements")
            .iter()
            .find(|d| d.id == device_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("équipement commandable"))?;
        if !device.enabled {
            return Err(AppError::Conflict("équipement désactivé".into()));
        }
        // Bascule : résolue d'après le dernier état rapporté.
        let cmd = match cmd {
            DeviceCommand::Switch(SwitchCommand::Toggle) => match self.state_of(device_id).and_then(|s| s.on) {
                Some(true) => DeviceCommand::Switch(SwitchCommand::Off),
                Some(false) => DeviceCommand::Switch(SwitchCommand::On),
                None => {
                    return Err(AppError::Conflict(
                        "état actuel inconnu : choisissez « allumer » ou « éteindre »".into(),
                    ));
                }
            },
            other => other,
        };
        let current = self.state_of(device_id).and_then(|s| s.state);
        let dispatch = match (&device.controller, cmd) {
            (Controller::Shutter { caps, config }, DeviceCommand::Shutter(c)) => match config.shelly_http() {
                Some(shelly) => shelly_http::command_path(shelly, caps, c, value).map(|path| Dispatch::ShellyHttp {
                    config: shelly.clone(),
                    path,
                }),
                None => shutter::command_payload(config, caps, c, value).map(Dispatch::mqtt),
            },
            (Controller::Switch(config), DeviceCommand::Switch(c)) => {
                switch::command_payload(config, c).map(Dispatch::mqtt)
            }
            (Controller::Gate { config, .. }, c) => match c.as_gate() {
                Some(c) => gate::command_payload(config, c, current).map(Dispatch::mqtt),
                None => Err("commande incompatible avec ce type d'équipement".to_string()),
            },
            _ => Err("commande incompatible avec ce type d'équipement".to_string()),
        }
        .map_err(AppError::Conflict)?;
        let value = match cmd {
            DeviceCommand::Shutter(ShutterCommand::SetPosition) => value,
            _ => None,
        };
        let (qos, retain, timeout_seconds, min_interval_ms) = device.delivery();

        {
            let pending = self.pending.lock().expect("verrou commandes");
            // Une impulsion peut être répétée : c'est ainsi qu'on arrête une
            // motorisation en mouvement.
            let repeatable = cmd == DeviceCommand::Gate(GateCommand::Pulse);
            // En impulsion, « ouvrir » ou « fermer » pendant une course non
            // confirmée arrêterait la motorisation (un contact sur la seule
            // position « fermé » rapporte « ouvert » pendant la fermeture).
            let directional_pulse = matches!(&device.controller, Controller::Gate { config, .. } if config.control == ControlMode::Pulse)
                && matches!(cmd.as_gate(), Some(GateCommand::Open | GateCommand::Close));
            if let Some(p) = pending.get(&device_id).filter(|p| p.deadline > Utc::now()) {
                if p.command == cmd && !repeatable {
                    return Err(AppError::TooManyRequests(
                        "une commande identique attend déjà sa confirmation".into(),
                    ));
                }
                if directional_pulse {
                    return Err(AppError::Conflict(
                        "mouvement possiblement en cours (commande non confirmée) : utilisez « Actionner »".into(),
                    ));
                }
            }
        }
        {
            let mut last = self.last_command.lock().expect("verrou commandes");
            let min_interval = Duration::from_millis(min_interval_ms);
            if last.get(&device_id).is_some_and(|t| t.elapsed() < min_interval) {
                return Err(AppError::TooManyRequests(
                    "commande trop rapprochée de la précédente".into(),
                ));
            }
            last.insert(device_id, Instant::now());
        }

        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO device_commands (id, device_id, command, value, status, source) VALUES ($1, $2, $3, $4, 'pending', $5)")
            .bind(id)
            .bind(device_id)
            .bind(cmd.as_str())
            .bind(value)
            .bind(source)
            .execute(&app.db)
            .await?;

        // Un module HTTP renvoie l'état du volet en réponse à la commande.
        let (result, immediate) = match dispatch {
            Dispatch::Mqtt { topic, payload } => (
                self.publisher.publish(&topic, payload.into_bytes(), qos, retain).await,
                None,
            ),
            Dispatch::ShellyHttp { config, path } => match self.shelly_command(app, device_id, &config, &path).await {
                Ok(report) => (Ok(()), report),
                Err(e) => (Err(e), None),
            },
        };
        let has_feedback = device.has_feedback();
        let (status, error) = match &result {
            Ok(()) if has_feedback => ("sent", None),
            Ok(()) => ("unconfirmable", None),
            Err(e) => ("failed", Some(e.clone())),
        };
        let mut record: CommandRecord = sqlx::query_as(&format!("UPDATE device_commands SET status = $2, error = $3, sent_at = CASE WHEN $2 = 'failed' THEN NULL ELSE now() END
             WHERE id = $1 RETURNING {COMMAND_COLUMNS}"))
        .bind(id)
        .bind(status)
        .bind(&error)
        .fetch_one(&app.db)
        .await?;

        if status == "sent" {
            let deadline = Utc::now() + chrono::Duration::seconds(timeout_seconds.into());
            self.pending.lock().expect("verrou commandes").insert(
                device_id,
                PendingCommand {
                    id,
                    command: cmd,
                    target: value,
                    baseline: current,
                    deadline,
                },
            );
        }
        let message = match status {
            "failed" => format!(
                "Échec de la commande « {} » pour {} : {}",
                cmd.label(),
                device.name,
                error.clone().unwrap_or_default()
            ),
            "unconfirmable" => format!(
                "Commande « {} » transmise à {} (aucun retour d'état configuré : exécution non confirmée)",
                cmd.label(),
                device.name
            ),
            _ => format!(
                "Commande « {} » transmise à {}, en attente de confirmation",
                cmd.label(),
                device.name
            ),
        };
        app.events.emit(
            NewEvent::new(
                Category::Device,
                if status == "failed" {
                    Severity::Error
                } else {
                    Severity::Info
                },
                source,
                message,
            )
            .device(device_id)
            .details(json!({ "command": cmd.as_str(), "value": value, "status": status })),
        );
        app.hub.publish("device_command", &record);
        if let Err(e) = result {
            return Err(AppError::Unavailable(format!("commande non transmise : {e}")));
        }
        if let Some(report) = immediate {
            // L'état renvoyé peut déjà confirmer la commande.
            self.apply_report(app, &device, &Report::Shutter(report), Utc::now())
                .await;
            if let Some(updated) = sqlx::query_as(&format!("{SELECT_COMMAND} WHERE id = $1"))
                .bind(id)
                .fetch_optional(&app.db)
                .await?
            {
                record = updated;
            }
        }
        Ok(record)
    }

    /// Commande plusieurs volets à la suite (`device_ids` absent : tous les
    /// volets activés). Chaque volet garde ses propres protections ; un refus
    /// n'interrompt pas les envois suivants.
    pub async fn send_shutter_group(
        &self,
        app: &AppState,
        cmd: ShutterCommand,
        value: Option<f64>,
        device_ids: Option<&[Uuid]>,
        source: &str,
    ) -> AppResult<Vec<GroupCommandResult>> {
        if !app.settings.get().security.device_commands_enabled {
            return Err(AppError::Forbidden(
                "l'envoi de commandes aux équipements est désactivé (Configuration > Sécurité)".into(),
            ));
        }
        let shutters: Vec<(Uuid, String, bool)> = self
            .devices
            .read()
            .expect("verrou équipements")
            .iter()
            .filter(|d| matches!(d.controller, Controller::Shutter { .. }))
            .map(|d| (d.id, d.name.clone(), d.enabled))
            .collect();
        let targets: Vec<(Uuid, String)> = match device_ids {
            Some(ids) => {
                if ids.is_empty() {
                    return Err(AppError::field("device_ids", "au moins un volet attendu"));
                }
                if let Some(unknown) = ids.iter().find(|id| !shutters.iter().any(|(s, _, _)| s == *id)) {
                    return Err(AppError::field("device_ids", format!("volet introuvable : {unknown}")));
                }
                shutters
                    .into_iter()
                    .filter(|(id, _, _)| ids.contains(id))
                    .map(|(id, name, _)| (id, name))
                    .collect()
            }
            None => shutters
                .into_iter()
                .filter(|(_, _, enabled)| *enabled)
                .map(|(id, name, _)| (id, name))
                .collect(),
        };
        if targets.is_empty() {
            return Err(AppError::Conflict("aucun volet activé à commander".into()));
        }
        let mut results = Vec::with_capacity(targets.len());
        for (device_id, name) in targets {
            let outcome = self.send_command(app, device_id, cmd.into(), value, source).await;
            let (record, error) = match outcome {
                Ok(record) => (Some(record), None),
                Err(e) => (None, Some(e.to_string())),
            };
            results.push(GroupCommandResult {
                device_id,
                name,
                record,
                error,
            });
        }
        Ok(results)
    }

    /// Traite un éventuel message de retour d'état (volet, prise).
    pub async fn handle_state_message(&self, app: &AppState, msg: &InboundMessage) -> Vec<BindingResult> {
        let matching: Vec<DeviceRuntime> = self
            .devices
            .read()
            .expect("verrou équipements")
            .iter()
            .filter(|d| d.enabled && d.state_topic().is_some_and(|t| topic_matches(t, &msg.topic)))
            .cloned()
            .collect();
        let mut results = Vec::new();
        for d in matching {
            let parsed = match &d.controller {
                Controller::Shutter { config, .. } => shutter::parse_state(config, &msg.payload).map(|r| {
                    let text = format!("état volet : {:?}, position : {:?}", r.state, r.position);
                    (Report::Shutter(r), text)
                }),
                Controller::Switch(config) => switch::parse_state(config, &msg.payload).map(|on| {
                    let text = format!("état : {}", if on { "allumé" } else { "éteint" });
                    (Report::Switch(on), text)
                }),
                Controller::Gate { config, kind } => gate::parse_state(config, &msg.payload).map(|state| {
                    let text = format!("état : {}", gate::state_text(kind, state));
                    (Report::Gate(state), text)
                }),
            };
            let (status, message) = match parsed {
                Ok((report, text)) => {
                    self.apply_report(app, &d, &report, msg.received_at).await;
                    (BindingResultStatus::Ok, text)
                }
                Err(e) => (BindingResultStatus::Error, e),
            };
            results.push(BindingResult {
                binding_id: d.id,
                device_id: d.id,
                device_name: d.name.clone(),
                status,
                values: Vec::new(),
                message: Some(message),
                timestamp_source: None,
            });
        }
        results
    }

    async fn apply_report(&self, app: &AppState, d: &DeviceRuntime, report: &Report, at: DateTime<Utc>) {
        let (view, previous) = {
            let mut states = self.states.write().expect("verrou états");
            let previous = states.get(&d.id).cloned();
            let view = match report {
                Report::Shutter(r) => DeviceStateView {
                    device_id: d.id,
                    state: r.state.or(previous.as_ref().and_then(|p| p.state)),
                    position: r.position.or(previous.as_ref().and_then(|p| p.position)),
                    on: None,
                    reported_at: at,
                },
                Report::Switch(on) => DeviceStateView {
                    device_id: d.id,
                    state: None,
                    position: None,
                    on: Some(*on),
                    reported_at: at,
                },
                Report::Gate(state) => DeviceStateView {
                    device_id: d.id,
                    state: Some(*state),
                    position: None,
                    on: None,
                    reported_at: at,
                },
            };
            states.insert(d.id, view.clone());
            (view, previous)
        };
        let state_text = match view.on {
            Some(true) => Some("on".to_string()),
            Some(false) => Some("off".to_string()),
            None => view
                .state
                .and_then(|st| serde_json::to_value(st).ok())
                .and_then(|v| v.as_str().map(str::to_string)),
        };
        if let Err(e) = sqlx::query(
            "INSERT INTO device_states (device_id, state, position, reported_at) VALUES ($1, $2, $3, $4)
             ON CONFLICT (device_id) DO UPDATE SET state = EXCLUDED.state, position = EXCLUDED.position, reported_at = EXCLUDED.reported_at",
        )
        .bind(d.id)
        .bind(state_text)
        .bind(view.position)
        .bind(at)
        .execute(&app.db)
        .await
        {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "état d'équipement non enregistré");
        }
        app.hub.publish("device_state", &view);

        // Ouverture ou fermeture d'une porte de garage ou d'un portail, quelle
        // qu'en soit l'origine (tableau de bord, télécommande, bouton).
        if let (Controller::Gate { kind, .. }, Report::Gate(state)) = (&d.controller, report) {
            let was = previous.as_ref().and_then(|p| p.state);
            if matches!(state, PhysicalState::Open | PhysicalState::Closed) && was.is_some_and(|w| w != *state) {
                app.events.emit(
                    NewEvent::new(
                        Category::Device,
                        Severity::Info,
                        "device",
                        format!("« {} » {}", d.name, gate::state_text(kind, *state)),
                    )
                    .device(d.id),
                );
            }
        }

        // Changement d'état d'une prise (commande ou bouton du module).
        if let (Some(on), Some(was)) = (view.on, previous.and_then(|p| p.on)) {
            if on != was {
                app.events.emit(
                    NewEvent::new(
                        Category::Device,
                        Severity::Info,
                        "device",
                        format!("« {} » {}", d.name, if on { "allumé(e)" } else { "éteint(e)" }),
                    )
                    .device(d.id),
                );
            }
        }

        let pending = self.pending.lock().expect("verrou commandes").get(&d.id).cloned();
        if let Some(p) = pending {
            let confirmed = match (p.command, report) {
                (DeviceCommand::Shutter(c), Report::Shutter(r)) => shutter::confirms(c, p.target, r),
                (DeviceCommand::Switch(c), Report::Switch(on)) => switch::confirms(c, *on),
                (c, Report::Gate(state)) => c.as_gate().is_some_and(|c| gate::confirms(c, p.baseline, *state)),
                _ => false,
            };
            if confirmed {
                self.pending.lock().expect("verrou commandes").remove(&d.id);
                let updated: Result<Option<CommandRecord>, _> = sqlx::query_as(&format!("UPDATE device_commands SET status = 'confirmed', confirmed_at = now() WHERE id = $1 AND status = 'sent'
                     RETURNING {COMMAND_COLUMNS}"))
                .bind(p.id)
                .fetch_optional(&app.db)
                .await;
                if let Ok(Some(record)) = updated {
                    app.events.emit(
                        NewEvent::new(
                            Category::Device,
                            Severity::Info,
                            "device",
                            format!("Commande « {} » confirmée par {}", p.command.label(), d.name),
                        )
                        .device(d.id),
                    );
                    app.hub.publish("device_command", &record);
                }
            }
        }
    }

    /// Passe en « timeout » les commandes non confirmées dans le délai.
    pub async fn check_timeouts(&self, app: &AppState) {
        let now = Utc::now();
        let expired: Vec<(Uuid, PendingCommand)> = {
            let mut pending = self.pending.lock().expect("verrou commandes");
            let ids: Vec<Uuid> = pending
                .iter()
                .filter(|(_, p)| p.deadline <= now)
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| pending.remove(&id).map(|p| (id, p)))
                .collect()
        };
        for (device_id, p) in expired {
            let updated: Result<Option<CommandRecord>, _> = sqlx::query_as(&format!(
                "UPDATE device_commands SET status = 'timeout', error = 'aucune confirmation reçue dans le délai'
                 WHERE id = $1 AND status = 'sent'
                 RETURNING {COMMAND_COLUMNS}"
            ))
            .bind(p.id)
            .fetch_optional(&app.db)
            .await;
            if let Ok(Some(record)) = updated {
                let name = self
                    .devices
                    .read()
                    .expect("verrou équipements")
                    .iter()
                    .find(|d| d.id == device_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                app.events.emit(
                    NewEvent::new(
                        Category::Device,
                        Severity::Warning,
                        "device",
                        format!(
                            "Aucune confirmation reçue pour la commande « {} » de {}",
                            p.command.label(),
                            name
                        ),
                    )
                    .device(device_id),
                );
                app.hub.publish("device_command", &record);
            }
        }
    }
}

pub async fn list_commands(db: &PgPool, device_id: Uuid, limit: i64) -> Result<Vec<CommandRecord>, sqlx::Error> {
    sqlx::query_as(&format!(
        "{SELECT_COMMAND} WHERE device_id = $1 ORDER BY requested_at DESC LIMIT $2"
    ))
    .bind(device_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await
}

pub async fn last_command(db: &PgPool, device_id: Uuid) -> Result<Option<CommandRecord>, sqlx::Error> {
    sqlx::query_as(&format!(
        "{SELECT_COMMAND} WHERE device_id = $1 ORDER BY requested_at DESC LIMIT 1"
    ))
    .bind(device_id)
    .fetch_optional(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::decoder::FieldMapping;

    fn device(kind: &str, config: Option<Value>) -> DeviceInput {
        DeviceInput {
            name: "Volet salon".into(),
            room_id: None,
            kind: kind.into(),
            enabled: true,
            capabilities: None,
            config,
        }
    }

    #[test]
    fn device_validation() {
        assert!(validate_device(&device("sensor", None)).is_ok());
        assert!(validate_device(&device("toaster", None)).is_err());
        assert!(validate_device(&device("shutter", Some(json!({"command_topic": "a/+/b"})))).is_err());
        assert!(validate_device(&device("shutter", Some(json!({"command_topic": "volets/salon/set"})))).is_ok());
        assert!(validate_device(&device("sensor", Some(json!([1, 2])))).is_err());
        assert!(validate_device(&device("switch", Some(json!({"command_topic": "prise/#"})))).is_err());
        assert!(
            validate_device(&device(
                "switch",
                Some(json!({"command_topic": "cmnd/prise/POWER", "payload_on": "ON", "payload_off": "OFF"}))
            ))
            .is_ok()
        );
        assert!(validate_device(&device("garage_door", Some(json!({"command_topic": "garage/rpc"})))).is_ok());
        assert!(validate_device(&device("gate", Some(json!({"pedestrian_topic": "portail/+"})))).is_err());
        assert!(validate_device(&device("gate", Some(json!({"control": "toggle"})))).is_err());
        assert!(validate_device(&device("climate", Some(json!({"command_topic": "command/GuestAC"})))).is_ok());
        assert!(validate_device(&device("climate", Some(json!({"command_topic": "command/#"})))).is_err());
        assert!(validate_device(&device("climate", Some(json!({"min_temperature": "froid"})))).is_err());
    }

    #[test]
    fn device_commands_are_named_by_their_command_alone() {
        let parse = |v: Value| serde_json::from_value::<DeviceCommand>(v);
        assert_eq!(
            parse(json!("close")).unwrap(),
            DeviceCommand::Shutter(ShutterCommand::Close)
        );
        assert_eq!(parse(json!("on")).unwrap(), DeviceCommand::Switch(SwitchCommand::On));
        assert_eq!(parse(json!("pulse")).unwrap(), DeviceCommand::Gate(GateCommand::Pulse));
        assert!(parse(json!("explode")).is_err());
        assert_eq!(parse(json!("open")).unwrap().as_gate(), Some(GateCommand::Open));
        assert_eq!(parse(json!("set_position")).unwrap().as_gate(), None);
        assert_eq!(parse(json!("on")).unwrap().as_gate(), None);
        assert_eq!(
            serde_json::to_value(DeviceCommand::Switch(SwitchCommand::Toggle)).unwrap(),
            json!("toggle")
        );
        assert_eq!(DeviceCommand::from(ShutterCommand::Stop).label(), "arrêter");
    }

    #[test]
    fn binding_validation() {
        let ok = BindingInput {
            topic: "ShellyHTG3/salon".into(),
            include_subtopics: true,
            enabled: true,
            decoder: DecoderConfig::Auto { kind: None },
            stale_after_seconds: Some(3600),
            offline_after_seconds: None,
        };
        assert!(validate_binding(&ok).is_ok());
        let bad = BindingInput {
            topic: "a/#/b".into(),
            decoder: DecoderConfig::Json {
                fields: vec![],
                timestamp_path: None,
            },
            stale_after_seconds: Some(5),
            offline_after_seconds: Some(1),
            ..ok.clone()
        };
        match validate_binding(&bad) {
            Err(AppError::Validation(fields)) => assert!(fields.len() >= 3, "{fields:?}"),
            other => panic!("{:?}", other.is_ok()),
        }
        let json_ok = BindingInput {
            decoder: DecoderConfig::Json {
                fields: vec![FieldMapping {
                    path: "tC".into(),
                    kind: "temperature".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                }],
                timestamp_path: None,
            },
            ..ok
        };
        assert!(validate_binding(&json_ok).is_ok());
    }

    #[tokio::test]
    async fn recording_publisher_never_sends_anything() {
        let p = RecordingPublisher::default();
        p.publish("volets/salon/set", b"OPEN".to_vec(), 1, false).await.unwrap();
        assert_eq!(p.published.lock().unwrap().len(), 1);
        *p.fail_with.lock().unwrap() = Some("hors ligne".into());
        assert!(p.publish("x", vec![], 0, false).await.is_err());
    }
}
