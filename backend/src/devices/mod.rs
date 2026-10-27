//! Équipements génériques (capteurs, volets, compteurs...) et liaisons MQTT.
//!
//! Un équipement déclare des capacités et une configuration propres à son
//! type. Les équipements commandables passent par [`DeviceService`], qui
//! applique les protections (autorisation globale, anti-rebond, commande en
//! double, délai de confirmation) et ne considère une commande exécutée
//! qu'après un retour d'état cohérent.

pub mod shutter;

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

use self::shutter::{PhysicalState, ShutterCapabilities, ShutterCommand, ShutterConfig, ShutterReport};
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

pub const DEVICE_KINDS: [&str; 5] = ["sensor", "shutter", "switch", "energy_meter", "other"];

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
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceStateView {
    pub device_id: Uuid,
    pub state: Option<PhysicalState>,
    pub position: Option<f64>,
    pub reported_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
struct ShutterRuntime {
    id: Uuid,
    name: String,
    enabled: bool,
    caps: ShutterCapabilities,
    config: ShutterConfig,
}

#[derive(Debug, Clone)]
struct PendingCommand {
    id: Uuid,
    command: ShutterCommand,
    target: Option<f64>,
    deadline: DateTime<Utc>,
}

type StateRow = (Uuid, Option<String>, Option<f64>, DateTime<Utc>);

pub struct DeviceService {
    publisher: Arc<dyn CommandPublisher>,
    shutters: RwLock<Vec<ShutterRuntime>>,
    pending: Mutex<HashMap<Uuid, PendingCommand>>,
    last_command: Mutex<HashMap<Uuid, Instant>>,
    states: RwLock<HashMap<Uuid, DeviceStateView>>,
}

const SELECT_COMMAND: &str = "SELECT id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at FROM device_commands";

impl DeviceService {
    pub fn new(publisher: Arc<dyn CommandPublisher>) -> Self {
        Self {
            publisher,
            shutters: RwLock::new(Vec::new()),
            pending: Mutex::new(HashMap::new()),
            last_command: Mutex::new(HashMap::new()),
            states: RwLock::new(HashMap::new()),
        }
    }

    pub async fn reload(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        let rows = list_devices(db, None, Some("shutter")).await?;
        let shutters = rows
            .into_iter()
            .map(|d| ShutterRuntime {
                id: d.id,
                name: d.name,
                enabled: d.enabled,
                caps: serde_json::from_value(d.capabilities).unwrap_or_default(),
                config: serde_json::from_value(d.config).unwrap_or_default(),
            })
            .collect();
        *self.shutters.write().expect("verrou volets") = shutters;
        let states: Vec<StateRow> = sqlx::query_as("SELECT device_id, state, position, reported_at FROM device_states")
            .fetch_all(db)
            .await?;
        let mut map = self.states.write().expect("verrou états");
        for (device_id, state, position, reported_at) in states {
            let state = state.and_then(|s| serde_json::from_value(Value::String(s)).ok());
            map.insert(
                device_id,
                DeviceStateView {
                    device_id,
                    state,
                    position,
                    reported_at,
                },
            );
        }
        Ok(())
    }

    pub fn state_topics(&self) -> Vec<String> {
        self.shutters
            .read()
            .expect("verrou volets")
            .iter()
            .filter(|s| s.enabled)
            .filter_map(|s| s.config.state_topic.clone().filter(|t| !t.is_empty()))
            .collect()
    }

    pub fn state_of(&self, device_id: Uuid) -> Option<DeviceStateView> {
        self.states.read().expect("verrou états").get(&device_id).cloned()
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
        cmd: ShutterCommand,
        value: Option<f64>,
        source: &str,
    ) -> AppResult<CommandRecord> {
        if !app.settings.get().security.device_commands_enabled {
            return Err(AppError::Forbidden(
                "l'envoi de commandes aux équipements est désactivé (Configuration > Sécurité)".into(),
            ));
        }
        let shutter = self
            .shutters
            .read()
            .expect("verrou volets")
            .iter()
            .find(|s| s.id == device_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("volet"))?;
        if !shutter.enabled {
            return Err(AppError::Conflict("équipement désactivé".into()));
        }
        let (topic, payload) =
            shutter::command_payload(&shutter.config, &shutter.caps, cmd, value).map_err(AppError::Conflict)?;

        {
            let pending = self.pending.lock().expect("verrou commandes");
            if let Some(p) = pending.get(&device_id) {
                if p.command == cmd && p.deadline > Utc::now() {
                    return Err(AppError::TooManyRequests(
                        "une commande identique attend déjà sa confirmation".into(),
                    ));
                }
            }
        }
        {
            let mut last = self.last_command.lock().expect("verrou commandes");
            let min_interval = Duration::from_millis(shutter.config.min_command_interval_ms);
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

        let result = self
            .publisher
            .publish(&topic, payload.into_bytes(), shutter.config.qos, shutter.config.retain)
            .await;
        let has_feedback = shutter.config.state_topic.as_deref().is_some_and(|t| !t.is_empty());
        let (status, error) = match &result {
            Ok(()) if has_feedback => ("sent", None),
            Ok(()) => ("unconfirmable", None),
            Err(e) => ("failed", Some(e.clone())),
        };
        let record: CommandRecord = sqlx::query_as("UPDATE device_commands SET status = $2, error = $3, sent_at = CASE WHEN $2 = 'failed' THEN NULL ELSE now() END
             WHERE id = $1 RETURNING id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at")
        .bind(id)
        .bind(status)
        .bind(&error)
        .fetch_one(&app.db)
        .await?;

        if status == "sent" {
            let deadline = Utc::now() + chrono::Duration::seconds(shutter.config.confirmation_timeout_seconds.into());
            self.pending.lock().expect("verrou commandes").insert(
                device_id,
                PendingCommand {
                    id,
                    command: cmd,
                    target: value,
                    deadline,
                },
            );
        }
        let message = match status {
            "failed" => format!(
                "Échec de la commande « {} » pour {} : {}",
                cmd.label(),
                shutter.name,
                error.clone().unwrap_or_default()
            ),
            "unconfirmable" => format!(
                "Commande « {} » transmise à {} (aucun retour d'état configuré : exécution non confirmée)",
                cmd.label(),
                shutter.name
            ),
            _ => format!(
                "Commande « {} » transmise à {}, en attente de confirmation",
                cmd.label(),
                shutter.name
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
        Ok(record)
    }

    /// Traite un éventuel message de retour d'état de volet.
    pub async fn handle_state_message(&self, app: &AppState, msg: &InboundMessage) -> Vec<BindingResult> {
        let matching: Vec<ShutterRuntime> = self
            .shutters
            .read()
            .expect("verrou volets")
            .iter()
            .filter(|s| {
                s.enabled
                    && s.config
                        .state_topic
                        .as_deref()
                        .is_some_and(|t| !t.is_empty() && topic_matches(t, &msg.topic))
            })
            .cloned()
            .collect();
        let mut results = Vec::new();
        for s in matching {
            match shutter::parse_state(&s.config, &msg.payload) {
                Ok(report) => {
                    self.apply_report(app, &s, &report, msg.received_at).await;
                    results.push(BindingResult {
                        binding_id: s.id,
                        device_id: s.id,
                        device_name: s.name.clone(),
                        status: BindingResultStatus::Ok,
                        values: Vec::new(),
                        message: Some(format!(
                            "état volet : {:?}, position : {:?}",
                            report.state, report.position
                        )),
                        timestamp_source: None,
                    });
                }
                Err(e) => results.push(BindingResult {
                    binding_id: s.id,
                    device_id: s.id,
                    device_name: s.name.clone(),
                    status: BindingResultStatus::Error,
                    values: Vec::new(),
                    message: Some(e),
                    timestamp_source: None,
                }),
            }
        }
        results
    }

    async fn apply_report(&self, app: &AppState, s: &ShutterRuntime, report: &ShutterReport, at: DateTime<Utc>) {
        let view = {
            let mut states = self.states.write().expect("verrou états");
            let previous = states.get(&s.id).cloned();
            let view = DeviceStateView {
                device_id: s.id,
                state: report.state.or(previous.as_ref().and_then(|p| p.state)),
                position: report.position.or(previous.as_ref().and_then(|p| p.position)),
                reported_at: at,
            };
            states.insert(s.id, view.clone());
            view
        };
        let state_text = view
            .state
            .and_then(|st| serde_json::to_value(st).ok())
            .and_then(|v| v.as_str().map(str::to_string));
        if let Err(e) = sqlx::query(
            "INSERT INTO device_states (device_id, state, position, reported_at) VALUES ($1, $2, $3, $4)
             ON CONFLICT (device_id) DO UPDATE SET state = EXCLUDED.state, position = EXCLUDED.position, reported_at = EXCLUDED.reported_at",
        )
        .bind(s.id)
        .bind(state_text)
        .bind(view.position)
        .bind(at)
        .execute(&app.db)
        .await
        {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "état de volet non enregistré");
        }
        app.hub.publish("device_state", &view);

        let pending = self.pending.lock().expect("verrou commandes").get(&s.id).cloned();
        if let Some(p) = pending {
            if shutter::confirms(p.command, p.target, report) {
                self.pending.lock().expect("verrou commandes").remove(&s.id);
                let updated: Result<Option<CommandRecord>, _> = sqlx::query_as("UPDATE device_commands SET status = 'confirmed', confirmed_at = now() WHERE id = $1 AND status = 'sent'
                     RETURNING id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at")
                .bind(p.id)
                .fetch_optional(&app.db)
                .await;
                if let Ok(Some(record)) = updated {
                    app.events.emit(
                        NewEvent::new(
                            Category::Device,
                            Severity::Info,
                            "device",
                            format!("Commande « {} » confirmée par {}", p.command.label(), s.name),
                        )
                        .device(s.id),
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
            let updated: Result<Option<CommandRecord>, _> = sqlx::query_as(
                "UPDATE device_commands SET status = 'timeout', error = 'aucune confirmation reçue dans le délai'
                 WHERE id = $1 AND status = 'sent'
                 RETURNING id, device_id, command, value, status, source, error, requested_at, sent_at, confirmed_at",
            )
            .bind(p.id)
            .fetch_optional(&app.db)
            .await;
            if let Ok(Some(record)) = updated {
                let name = self
                    .shutters
                    .read()
                    .expect("verrou volets")
                    .iter()
                    .find(|s| s.id == device_id)
                    .map(|s| s.name.clone())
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
