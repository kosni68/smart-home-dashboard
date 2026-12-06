//! Découverte automatique des capteurs MQTT.
//!
//! Chaque message reçu est analysé, sans effet sur les mesures, pour proposer
//! des capteurs prêts à ajouter avec leurs liaisons :
//! - **Home Assistant** : annonces `<préfixe>/sensor/…/config` (Zigbee2MQTT,
//!   Tasmota, ESPHome, Shelly…), regroupées par appareil ;
//! - **Shelly Gen2/Gen3** : topics `<préfixe>/status/temperature:0`… et
//!   `<préfixe>/events/rpc`, liés au préfixe avec le décodage automatique ;
//!   les appareils sur batterie (H&T, détecteur de fumée Plus Smoke) ne se
//!   réveillent que périodiquement (`sys.wakeup_period`) : les délais de
//!   fraîcheur proposés en tiennent compte ;
//! - **volets Shelly Gen2/Gen3** : composant `cover:<id>` (topic
//!   `<préfixe>/status/cover:0` ou notifications `events/rpc`), proposé comme
//!   volet avec ses topics et payloads de commande ;
//! - **modules Shelly Gen2/Gen3** repérés par leur topic `<préfixe>/online` :
//!   pendant un scan, ceux en ligne sont interrogés en RPC sur `<préfixe>/rpc`
//!   (modèle, options MQTT, statut complet), ce qui révèle un volet immobile
//!   et vérifie ses options ; ceux hors ligne sont signalés ;
//! - **JSON** : payload dont le décodage automatique reconnaît des mesures ;
//! - **topics numériques** : `<base>/temperature`, `<base>/humidity`… (dont
//!   Shelly Gen1), regroupés par topic parent.
//!
//! Les annonces Home Assistant et les capteurs Shelly Gen1 sont souscrits en
//! permanence (option `mqtt.auto_discovery`) ; un scan ponctuel souscrit `#`
//! quelques secondes pour repérer les autres. Rien n'est créé sans l'accord
//! d'un administrateur ; les propositions écartées sont mémorisées en base.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Mutex, RwLock},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::PgPool;

use super::topic::validate_topic_name;
use crate::{
    crypto::sha256_hex,
    devices::shutter::{CommandPayloads, ShutterCapabilities, ShutterConfig, StateFormat, StateValues},
    sensors::{
        decoder::{DecoderConfig, FieldMapping, decode, parse_plain_number, suggest_kind},
        kinds::{normalize_unit, validate_value},
    },
};

pub const SCAN_DURATION: Duration = Duration::from_secs(30);
const MAX_DEVICES: usize = 300;
const MAX_NAME_CHARS: usize = 80;
/// Composants Shelly Gen2/Gen3 reconnus par le décodage automatique.
const SHELLY_COMPONENTS: &[&str] = &["temperature", "humidity", "devicepower", "smoke"];
/// Délai de fraîcheur par défaut d'une liaison (hors ligne présumé : triple).
const DEFAULT_STALE_AFTER: i64 = 7200;
/// Période de réveil d'un détecteur de fumée Shelly tant qu'elle n'a pas été
/// annoncée (`NotifyFullStatus`) : réglage d'usine, une fois par jour.
const SMOKE_WAKEUP_PERIOD: i64 = 86_400;
/// Source des requêtes RPC du scan : les modules Shelly répondent sur
/// `<RPC_SRC>/rpc`.
const RPC_SRC: &str = "smart-home-dashboard-discovery";
/// Requêtes RPC sans réponse au-delà desquelles les plus anciennes sont oubliées.
const MAX_PENDING_RPC: usize = 3 * MAX_DEVICES;
const OFFLINE_ISSUE: &str = "module hors ligne : le broker conserve son dernier état « online = false ». \
     Vérifiez son alimentation, son Wi-Fi et sa configuration MQTT (serveur, identifiants, \
     client ID propre à chaque module) ; un appareil sur batterie n'est en ligne qu'à son réveil";

/// Délais de fraîcheur pour une période de réveil donnée.
fn sleep_thresholds_for(period: i64) -> (i32, i32) {
    let margin = (period / 10).max(600);
    let stale = (period + margin).clamp(DEFAULT_STALE_AFTER, 7 * 86_400);
    let offline = (2 * period + margin).clamp((3 * DEFAULT_STALE_AFTER).max(stale), 30 * 86_400);
    (stale as i32, offline as i32)
}

/// Filtres souscrits en permanence quand la découverte est activée.
pub fn permanent_filters(ha_prefix: &str) -> [String; 2] {
    [format!("{ha_prefix}/sensor/#"), "shellies/+/sensor/+".to_string()]
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    HomeAssistant,
    Shelly,
    Json,
    Topics,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProposedBinding {
    pub topic: String,
    pub include_subtopics: bool,
    pub decoder: DecoderConfig,
    pub kinds: Vec<String>,
    /// Délais de fraîcheur adaptés à un appareil en sommeil (`None` : par défaut).
    pub stale_after_seconds: Option<i32>,
    pub offline_after_seconds: Option<i32>,
    /// Topic d'un message observé (repère une liaison existante).
    #[serde(skip)]
    sample_topic: String,
}

/// Volet proposé à l'ajout, avec sa configuration de commande.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProposedShutter {
    pub capabilities: ShutterCapabilities,
    pub config: ShutterConfig,
    /// Dernier état rapporté (`open`, `closing`, `calibrating`…).
    pub state: Option<String>,
    pub position: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Sample {
    pub kind: String,
    pub value: f64,
    pub unit: String,
}

/// Capteur proposé à l'ajout.
#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredDevice {
    /// Identifiant opaque (condensé de la source).
    pub key: String,
    pub source: Source,
    pub name: String,
    pub model: Option<String>,
    pub manufacturer: Option<String>,
    pub bindings: Vec<ProposedBinding>,
    /// Volet : équipement commandable, créé sans liaison de mesure.
    pub shutter: Option<ProposedShutter>,
    pub samples: Vec<Sample>,
    /// Mesures annoncées mais non prises en charge.
    pub issues: Vec<String>,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    /// Un topic du capteur est déjà lié à un équipement.
    pub configured: bool,
    pub ignored: bool,
}

/// Message à publier : requête RPC adressée à un module Shelly pendant un scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub topic: String,
    pub payload: Vec<u8>,
}

/// Requêtes RPC en lecture seule envoyées à un module Shelly en ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rpc {
    DeviceInfo,
    MqttConfig,
    Status,
}

impl Rpc {
    const ALL: [Rpc; 3] = [Rpc::DeviceInfo, Rpc::MqttConfig, Rpc::Status];

    fn method(self) -> &'static str {
        match self {
            Rpc::DeviceInfo => "Shelly.GetDeviceInfo",
            Rpc::MqttConfig => "MQTT.GetConfig",
            Rpc::Status => "Shelly.GetStatus",
        }
    }
}

/// Module Shelly Gen2/Gen3 repéré par son topic `<préfixe>/online`.
#[derive(Debug, Clone)]
struct ShellyModule {
    online: bool,
    /// Interrogé pendant le scan en cours.
    probed: bool,
    /// Modèle (`app` de `Shelly.GetDeviceInfo` : `Plus2PM`, `2PMG3`…).
    model: Option<String>,
    /// Options MQTT du module (`MQTT.GetConfig`).
    status_ntf: Option<bool>,
    enable_control: Option<bool>,
    first_seen: DateTime<Utc>,
    last_seen: DateTime<Utc>,
}

/// Mesure d'une annonce Home Assistant.
#[derive(Debug, Clone, PartialEq)]
struct HaEntity {
    state_topic: String,
    /// Chemin JSON ; `None` : le payload est la valeur.
    path: Option<String>,
    kind: String,
    unit: Option<String>,
}

#[derive(Debug, Clone)]
struct Device {
    source: Source,
    name: String,
    model: Option<String>,
    manufacturer: Option<String>,
    /// Home Assistant : mesures par topic d'annonce.
    entities: BTreeMap<String, HaEntity>,
    /// Autres sources : liaisons par topic.
    bindings: BTreeMap<String, ProposedBinding>,
    samples: BTreeMap<String, Sample>,
    /// Problèmes par topic d'annonce.
    issues: BTreeMap<String, String>,
    /// Volet Shelly.
    cover: Option<Cover>,
    /// Appareil Shelly sur batterie : période de réveil annoncée (secondes).
    wakeup_period: Option<i64>,
    first_seen: DateTime<Utc>,
    last_seen: DateTime<Utc>,
}

impl Device {
    fn new(source: Source, name: String, now: DateTime<Utc>) -> Self {
        Self {
            source,
            name,
            model: None,
            manufacturer: None,
            entities: BTreeMap::new(),
            bindings: BTreeMap::new(),
            samples: BTreeMap::new(),
            issues: BTreeMap::new(),
            cover: None,
            wakeup_period: None,
            first_seen: now,
            last_seen: now,
        }
    }

    /// Délais de fraîcheur d'un appareil qui ne se réveille que périodiquement :
    /// données anciennes après un réveil manqué, hors ligne présumé après deux,
    /// jamais plus stricts que les délais par défaut.
    fn sleep_thresholds(&self) -> Option<(i32, i32)> {
        let period = self
            .wakeup_period
            .or_else(|| self.samples.contains_key("smoke").then_some(SMOKE_WAKEUP_PERIOD))?;
        Some(sleep_thresholds_for(period))
    }

    /// Liaisons proposées ; pour Home Assistant, une par topic d'état (champs
    /// JSON regroupés), une seule mesure de chaque type par équipement.
    fn proposed(&self) -> (Vec<ProposedBinding>, Vec<String>) {
        if self.source != Source::HomeAssistant {
            let thresholds = self.sleep_thresholds();
            let bindings = self
                .bindings
                .values()
                .cloned()
                .map(|mut b| {
                    if let Some((stale, offline)) = thresholds {
                        b.stale_after_seconds = Some(stale);
                        b.offline_after_seconds = Some(offline);
                    }
                    b
                })
                .collect();
            return (bindings, Vec::new());
        }
        let mut issues = Vec::new();
        let mut kinds = HashSet::new();
        let mut by_topic: BTreeMap<&str, Vec<&HaEntity>> = BTreeMap::new();
        for e in self.entities.values() {
            if kinds.insert(e.kind.as_str()) {
                by_topic.entry(&e.state_topic).or_default().push(e);
            } else {
                issues.push(format!(
                    "plusieurs mesures « {} » : seule la première est proposée",
                    e.kind
                ));
            }
        }
        let bindings = by_topic
            .into_iter()
            .filter_map(|(topic, entities)| {
                let fields: Vec<FieldMapping> = entities
                    .iter()
                    .filter_map(|e| {
                        Some(FieldMapping {
                            path: e.path.clone()?,
                            kind: e.kind.clone(),
                            unit: e.unit.clone(),
                            scale: None,
                            offset: None,
                            min: None,
                            max: None,
                            optional: true,
                        })
                    })
                    .collect();
                let decoder = if !fields.is_empty() {
                    if fields.len() < entities.len() {
                        issues.push(format!(
                            "{topic} : valeurs brutes et JSON mélangées, seul le JSON est proposé"
                        ));
                    }
                    DecoderConfig::Json {
                        fields,
                        timestamp_path: None,
                    }
                } else {
                    let e = entities.first()?;
                    if entities.len() > 1 {
                        issues.push(format!(
                            "{topic} : plusieurs mesures sur une valeur brute, seule la première est proposée"
                        ));
                    }
                    DecoderConfig::Number {
                        kind: e.kind.clone(),
                        unit: e.unit.clone(),
                        scale: None,
                        offset: None,
                        min: None,
                        max: None,
                    }
                };
                let kinds = match &decoder {
                    DecoderConfig::Json { fields, .. } => fields.iter().map(|f| f.kind.clone()).collect(),
                    DecoderConfig::Number { kind, .. } => vec![kind.clone()],
                    _ => Vec::new(),
                };
                Some(ProposedBinding {
                    topic: topic.to_string(),
                    include_subtopics: false,
                    decoder,
                    kinds,
                    stale_after_seconds: None,
                    offline_after_seconds: None,
                    sample_topic: topic.to_string(),
                })
            })
            .collect();
        (bindings, issues)
    }
}

/// Volet Shelly Gen2/Gen3 (composant `cover:<id>`).
#[derive(Debug, Clone)]
struct Cover {
    prefix: String,
    id: u8,
    /// `status/cover:<id>` reçu : option « Generic status update over MQTT »
    /// activée, indispensable au retour d'état.
    status_seen: bool,
    /// Volet calibré : positionnement en % possible.
    pos_control: Option<bool>,
    state: Option<String>,
    position: Option<f64>,
}

impl Cover {
    fn state_topic(&self) -> String {
        format!("{}/status/cover:{}", self.prefix, self.id)
    }

    fn command_topic(&self) -> String {
        format!("{}/command/cover:{}", self.prefix, self.id)
    }

    /// Met à jour l'état d'après un statut complet ou partiel.
    fn update(&mut self, status: &Map<String, Value>) {
        if let Some(state) = status.get("state").and_then(Value::as_str) {
            self.state = Some(state.to_string());
        }
        if let Some(calibrated) = status.get("pos_control").and_then(Value::as_bool) {
            self.pos_control = Some(calibrated);
        }
        match status.get("current_pos") {
            // Position perdue (coupure de courant).
            Some(Value::Null) => self.position = None,
            Some(pos) => {
                if let Some(p) = pos.as_f64().filter(|p| (0.0..=100.0).contains(p)) {
                    self.position = Some(p);
                }
            }
            None => {}
        }
    }

    /// Commandes MQTT Shelly : `open`, `close`, `stop`, `pos,<0–100>` ;
    /// 100 % = ouvert, comme dans l'application.
    fn proposed(&self) -> ProposedShutter {
        let values = |v: &str| vec![v.to_string()];
        ProposedShutter {
            capabilities: ShutterCapabilities {
                open: true,
                close: true,
                stop: true,
                position: self.pos_control == Some(true),
            },
            config: ShutterConfig {
                command_topic: Some(self.command_topic()),
                payloads: CommandPayloads {
                    open: Some("open".into()),
                    close: Some("close".into()),
                    stop: Some("stop".into()),
                    position: Some("pos,{{position}}".into()),
                },
                state_topic: Some(self.state_topic()),
                state_format: StateFormat::Json,
                state_path: Some("state".into()),
                position_path: Some("current_pos".into()),
                state_values: StateValues {
                    open: values("open"),
                    closed: values("closed"),
                    opening: values("opening"),
                    closing: values("closing"),
                    stopped: values("stopped"),
                },
                ..ShutterConfig::default()
            },
            state: self.state.clone(),
            position: self.position,
        }
    }

    /// Problèmes, d'après les messages vus et les options MQTT du module
    /// quand il a répondu au scan.
    fn issues(&self, module: Option<&ShellyModule>) -> Vec<String> {
        let mut issues = Vec::new();
        if module.is_some_and(|m| !m.online) {
            issues.push(OFFLINE_ISSUE.to_string());
        }
        let status_ntf = module.and_then(|m| m.status_ntf);
        if status_ntf == Some(false) || (status_ntf.is_none() && !self.status_seen) {
            issues.push(
                "aucun retour d'état : activez « Generic status update over MQTT » sur le module, \
                 sans quoi les commandes ne peuvent pas être confirmées"
                    .to_string(),
            );
        }
        if module.and_then(|m| m.enable_control) == Some(false) {
            issues.push(
                "commandes MQTT désactivées : activez « Enable MQTT Control » sur le module, \
                 sans quoi il ignore les commandes"
                    .to_string(),
            );
        }
        if self.pos_control == Some(false) {
            issues.push(
                "volet non calibré : positionnement en % désactivé (calibrez-le depuis l'application Shelly)"
                    .to_string(),
            );
        }
        issues
    }
}

#[derive(Default)]
struct Inner {
    devices: HashMap<String, Device>,
    /// Topic d'état Home Assistant → appareil (aperçu des valeurs).
    ha_states: HashMap<String, String>,
    /// Modules Shelly Gen2/Gen3 par préfixe.
    modules: HashMap<String, ShellyModule>,
    /// Requêtes RPC en attente de réponse : identifiant → (préfixe, requête).
    pending_rpc: HashMap<u64, (String, Rpc)>,
    next_rpc_id: u64,
}

impl Inner {
    fn device(&mut self, key: &str, make: impl FnOnce() -> Device) -> &mut Device {
        if !self.devices.contains_key(key) && self.devices.len() >= MAX_DEVICES {
            // Évince le capteur vu le moins récemment.
            if let Some(oldest) = self
                .devices
                .iter()
                .min_by_key(|(_, d)| d.last_seen)
                .map(|(k, _)| k.clone())
            {
                self.devices.remove(&oldest);
            }
        }
        self.devices.entry(key.to_string()).or_insert_with(make)
    }

    fn rebuild_ha_index(&mut self) {
        self.ha_states = self
            .devices
            .iter()
            .flat_map(|(key, d)| d.entities.values().map(move |e| (e.state_topic.clone(), key.clone())))
            .collect();
    }
}

#[derive(Default)]
pub struct DiscoveryService {
    inner: Mutex<Inner>,
    ignored: RwLock<HashSet<String>>,
    scan_until: RwLock<Option<DateTime<Utc>>>,
}

fn key_of(source: &str, id: &str) -> String {
    sha256_hex(&format!("{source}\0{id}"))[..16].to_string()
}

impl DiscoveryService {
    pub async fn load_ignored(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        let keys: Vec<String> = sqlx::query_scalar("SELECT key FROM discovery_ignored")
            .fetch_all(db)
            .await?;
        *self.ignored.write().expect("verrou découverte") = keys.into_iter().collect();
        Ok(())
    }

    pub async fn set_ignored(&self, db: &PgPool, key: &str, ignored: bool) -> Result<(), sqlx::Error> {
        if ignored {
            sqlx::query("INSERT INTO discovery_ignored (key) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(key)
                .execute(db)
                .await?;
            self.ignored.write().expect("verrou découverte").insert(key.to_string());
        } else {
            sqlx::query("DELETE FROM discovery_ignored WHERE key = $1")
                .bind(key)
                .execute(db)
                .await?;
            self.ignored.write().expect("verrou découverte").remove(key);
        }
        Ok(())
    }

    /// Démarre un scan (souscription temporaire à `#`) ; renvoie sa fin. Les
    /// modules Shelly seront interrogés de nouveau.
    pub fn start_scan(&self) -> DateTime<Utc> {
        let ends_at = Utc::now() + chrono::Duration::seconds(SCAN_DURATION.as_secs() as i64);
        *self.scan_until.write().expect("verrou découverte") = Some(ends_at);
        let mut inner = self.inner.lock().expect("verrou découverte");
        for module in inner.modules.values_mut() {
            module.probed = false;
        }
        ends_at
    }

    pub fn scan_ends_at(&self) -> Option<DateTime<Utc>> {
        self.scan_until
            .read()
            .expect("verrou découverte")
            .filter(|end| *end > Utc::now())
    }

    pub fn scanning(&self) -> bool {
        self.scan_ends_at().is_some()
    }

    /// Analyse un message reçu ; renvoie les requêtes à publier (modules
    /// Shelly en ligne, interrogés une fois par scan).
    pub fn observe(&self, topic: &str, payload: &[u8], ha_prefix: &str, now: DateTime<Utc>) -> Vec<Probe> {
        if let Some(rest) = topic.strip_prefix(ha_prefix).and_then(|r| r.strip_prefix('/')) {
            if rest.starts_with("sensor/") && rest.ends_with("/config") {
                self.observe_ha_config(topic, rest, payload, now);
            }
            return Vec::new();
        }
        // Lu avant le verrou : jamais deux verrous tenus à la fois.
        let scanning = self.scanning();
        let mut inner = self.inner.lock().expect("verrou découverte");
        if let Some(key) = inner.ha_states.get(topic).cloned() {
            if let Some(device) = inner.devices.get_mut(&key) {
                observe_ha_state(device, topic, payload, now);
            }
            return Vec::new();
        }
        if let Some((prefix, online)) = shelly_online(topic, payload) {
            return observe_online(&mut inner, prefix, online, scanning, now);
        }
        let json = serde_json::from_slice::<Value>(payload).ok().filter(Value::is_object);
        if topic.strip_suffix("/rpc") == Some(RPC_SRC) {
            if let Some(reply) = &json {
                observe_rpc_reply(&mut inner, reply, now);
            }
            return Vec::new();
        }
        if let Some((prefix, id)) = shelly_cover_status(topic) {
            if let Some(Value::Object(status)) = &json {
                observe_cover(&mut inner, prefix, id, status, true, now);
            }
            return Vec::new();
        }
        if let Some(prefix) = shelly_prefix(topic) {
            // Notifications `events/rpc` : statut des composants dans `params`.
            let params = json.as_ref().and_then(|j| j.get("params")).and_then(Value::as_object);
            if let Some(params) = params {
                for (component, status) in params {
                    if let (Some(("cover", id)), Some(status)) = (shelly_component(component), status.as_object()) {
                        observe_cover(&mut inner, prefix, id, status, false, now);
                    }
                }
            }
            observe_shelly(&mut inner, prefix, topic, payload, now);
            // Appareil sur batterie : période de réveil (`NotifyFullStatus`).
            let wakeup = params
                .and_then(|p| p.get("sys"))
                .and_then(|sys| sys.get("wakeup_period"))
                .and_then(Value::as_i64)
                .filter(|p| (60..=7 * 86_400).contains(p));
            if let (Some(period), Some(device)) = (wakeup, inner.devices.get_mut(&key_of("shelly", prefix))) {
                device.wakeup_period = Some(period);
            }
        } else if json.is_some() {
            observe_json(&mut inner, topic, payload, now);
        } else {
            observe_numeric(&mut inner, topic, payload, now);
        }
        Vec::new()
    }

    fn observe_ha_config(&self, config_topic: &str, rest: &str, payload: &[u8], now: DateTime<Utc>) {
        let mut inner = self.inner.lock().expect("verrou découverte");
        // Annonce existante retirée ou modifiée : on la détache de son appareil.
        let previous = inner
            .devices
            .iter()
            .find(|(_, d)| d.entities.contains_key(config_topic) || d.issues.contains_key(config_topic))
            .map(|(k, _)| k.clone());
        if let Some(key) = &previous {
            if let Some(device) = inner.devices.get_mut(key) {
                device.entities.remove(config_topic);
                device.issues.remove(config_topic);
                if device.entities.is_empty() && device.issues.is_empty() {
                    inner.devices.remove(key);
                }
            }
        }
        if let Some(announce) = parse_ha_config(rest, payload) {
            let key = key_of("ha", &announce.device_id);
            let device = inner.device(&key, || Device::new(Source::HomeAssistant, announce.name.clone(), now));
            device.name = announce.name;
            device.model = announce.model.or(device.model.take());
            device.manufacturer = announce.manufacturer.or(device.manufacturer.take());
            device.last_seen = now;
            let mut state_topic = None;
            match announce.entity {
                Ok(Some(entity)) => {
                    state_topic = Some(entity.state_topic.clone());
                    device.entities.insert(config_topic.to_string(), entity);
                }
                Ok(None) => {}
                Err(issue) => {
                    device.issues.insert(config_topic.to_string(), issue);
                }
            }
            if device.entities.is_empty() && device.issues.is_empty() {
                inner.devices.remove(&key);
            }
            // Topic d'état vu avant son annonce : l'appareil Home Assistant prime.
            if let Some(topic) = state_topic {
                inner
                    .devices
                    .retain(|_, d| d.source == Source::HomeAssistant || !d.bindings.contains_key(&topic));
            }
        }
        inner.rebuild_ha_index();
    }

    /// Propositions, avec les capteurs déjà liés (`is_bound`), les volets
    /// déjà configurés (`is_controlled` : topic de commande ou d'état utilisé)
    /// et les propositions écartées.
    pub fn snapshot(
        &self,
        is_bound: impl Fn(&str) -> bool,
        is_controlled: impl Fn(&str) -> bool,
    ) -> Vec<DiscoveredDevice> {
        let ignored = self.ignored.read().expect("verrou découverte").clone();
        let inner = self.inner.lock().expect("verrou découverte");
        let mut out: Vec<DiscoveredDevice> = inner
            .devices
            .iter()
            .filter_map(|(key, d)| {
                let (bindings, mut issues) = d.proposed();
                issues.extend(d.issues.values().cloned());
                let module = d.cover.as_ref().and_then(|c| inner.modules.get(&c.prefix));
                if let Some(cover) = &d.cover {
                    issues.extend(cover.issues(module));
                }
                let module_model = module.and_then(|m| m.model.clone());
                if bindings.is_empty() && issues.is_empty() && d.cover.is_none() {
                    return None;
                }
                let configured = match &d.cover {
                    Some(c) => is_controlled(&c.state_topic()) || is_controlled(&c.command_topic()),
                    None => bindings.iter().any(|b| is_bound(&b.sample_topic)),
                };
                Some(DiscoveredDevice {
                    key: key.clone(),
                    source: d.source,
                    name: d.name.clone(),
                    manufacturer: d
                        .manufacturer
                        .clone()
                        .or_else(|| module_model.as_ref().map(|_| "Shelly".to_string())),
                    model: d.model.clone().or(module_model),
                    configured,
                    bindings,
                    shutter: d.cover.as_ref().map(Cover::proposed),
                    samples: d.samples.values().cloned().collect(),
                    issues,
                    first_seen: d.first_seen,
                    last_seen: d.last_seen,
                    ignored: ignored.contains(key),
                })
            })
            .collect();
        // Modules hors ligne dont on ne connaît rien d'autre : un volet connu
        // porte lui-même l'avertissement, un capteur sur batterie dort.
        let known: HashSet<&str> = inner
            .devices
            .values()
            .filter_map(|d| d.cover.as_ref())
            .map(|c| c.prefix.as_str())
            .collect();
        out.extend(
            inner
                .modules
                .iter()
                .filter(|(prefix, m)| {
                    !m.online
                        && !known.contains(prefix.as_str())
                        && !inner.devices.contains_key(&key_of("shelly", prefix))
                })
                .map(|(prefix, m)| {
                    let key = key_of("shelly-module", prefix);
                    // Module hors ligne : on ne sait rien de ses mesures, mais
                    // tous ses topics peuvent déjà être suivis. Délais de
                    // fraîcheur d'un appareil en sommeil, le temps qu'il se réveille.
                    let (stale, offline) = sleep_thresholds_for(SMOKE_WAKEUP_PERIOD);
                    let mut binding = auto_binding(prefix, true, &format!("{prefix}/online"));
                    binding.stale_after_seconds = Some(stale);
                    binding.offline_after_seconds = Some(offline);
                    DiscoveredDevice {
                        source: Source::Shelly,
                        name: humanize(prefix),
                        manufacturer: m.model.as_ref().map(|_| "Shelly".to_string()),
                        model: m.model.clone(),
                        configured: module_in_use(prefix, &is_bound, &is_controlled),
                        bindings: vec![binding],
                        shutter: None,
                        samples: Vec::new(),
                        issues: vec![OFFLINE_ISSUE.to_string()],
                        first_seen: m.first_seen,
                        last_seen: m.last_seen,
                        ignored: ignored.contains(&key),
                        key,
                    }
                }),
        );
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.key.cmp(&b.key))
        });
        out
    }

    pub fn get(
        &self,
        key: &str,
        is_bound: impl Fn(&str) -> bool,
        is_controlled: impl Fn(&str) -> bool,
    ) -> Option<DiscoveredDevice> {
        self.snapshot(is_bound, is_controlled)
            .into_iter()
            .find(|d| d.key == key)
    }
}

// ---------------------------------------------------------------------------
// Home Assistant
// ---------------------------------------------------------------------------

struct HaAnnounce {
    device_id: String,
    name: String,
    model: Option<String>,
    manufacturer: Option<String>,
    /// `Ok(None)` : mesure sans équivalent (signal, qualité de lien…), ignorée.
    entity: Result<Option<HaEntity>, String>,
}

/// Valeur d'une clé d'annonce, sous son nom complet ou abrégé.
fn field<'a>(obj: &'a Map<String, Value>, names: &[&str]) -> Option<&'a Value> {
    names.iter().find_map(|n| obj.get(*n)).filter(|v| !v.is_null())
}

fn text(obj: &Map<String, Value>, names: &[&str]) -> Option<String> {
    field(obj, names)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `rest` : `sensor/[<node_id>/]<object_id>/config`. `None` : annonce retirée
/// ou invalide.
fn parse_ha_config(rest: &str, payload: &[u8]) -> Option<HaAnnounce> {
    let segments: Vec<&str> = rest.split('/').collect();
    let (node_id, object_id) = match segments.as_slice() {
        ["sensor", object, "config"] => (None, *object),
        ["sensor", node, object, "config"] => (Some(*node), *object),
        _ => return None,
    };
    let obj = serde_json::from_slice::<Value>(payload).ok()?;
    let obj = obj.as_object()?;
    let base = text(obj, &["~"]);
    let expand = |t: String| match &base {
        Some(b) if t.starts_with('~') => format!("{b}{}", &t[1..]),
        Some(b) if t.ends_with('~') => format!("{}{b}", &t[..t.len() - 1]),
        _ => t,
    };
    let state_topic = text(obj, &["state_topic", "stat_t"]).map(expand)?;
    validate_topic_name(&state_topic).ok()?;

    let empty = Map::new();
    let dev = field(obj, &["device", "dev"])
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let identifier = match field(dev, &["identifiers", "ids"]) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(items)) => items.iter().find_map(|v| v.as_str().map(str::to_string)),
        _ => None,
    };
    let unique_id = text(obj, &["unique_id", "uniq_id"]);
    let device_id = identifier
        .map(|id| format!("id:{id}"))
        .or_else(|| node_id.map(|n| format!("node:{n}")))
        .or_else(|| unique_id.as_ref().map(|u| format!("uid:{u}")))
        .unwrap_or_else(|| format!("topic:{state_topic}"));
    let entity_name = text(obj, &["name"]);
    let name = text(dev, &["name"])
        .or_else(|| entity_name.clone())
        .unwrap_or_else(|| humanize(node_id.unwrap_or(object_id)));

    let unit = text(obj, &["unit_of_measurement", "unit_of_meas"]);
    let label = entity_name.unwrap_or_else(|| object_id.to_string());
    let kind = text(obj, &["device_class", "dev_cla"])
        .and_then(|dc| kind_from_device_class(&dc))
        .or_else(|| unit.as_deref().and_then(kind_from_unit))
        .or_else(|| {
            [object_id, unique_id.as_deref().unwrap_or_default()]
                .iter()
                .find_map(|id| kind_from_name(id))
        });
    let entity = match kind {
        None => Ok(None),
        Some(kind) => ha_entity(obj, kind, state_topic, unit, &label).map(Some),
    };
    Some(HaAnnounce {
        device_id,
        name: truncate_name(name),
        model: text(dev, &["model", "mdl"]),
        manufacturer: text(dev, &["manufacturer", "mf"]),
        entity,
    })
}

fn ha_entity(
    obj: &Map<String, Value>,
    kind: &str,
    state_topic: String,
    unit: Option<String>,
    label: &str,
) -> Result<HaEntity, String> {
    let template = text(obj, &["value_template", "val_tpl"]);
    let path = match template.as_deref().map(template_path) {
        None => None,
        Some(Ok(path)) => path,
        Some(Err(())) => {
            return Err(format!(
                "« {label} » : modèle de valeur non pris en charge ({})",
                template.unwrap_or_default()
            ));
        }
    };
    normalize_unit(kind, 1.0, unit.as_deref()).map_err(|e| format!("« {label} » : {e}"))?;
    Ok(HaEntity {
        state_topic,
        path,
        kind: kind.to_string(),
        unit,
    })
}

fn kind_from_device_class(class: &str) -> Option<&'static str> {
    Some(match class {
        "temperature" => "temperature",
        "humidity" => "humidity",
        "battery" => "battery",
        "pressure" | "atmospheric_pressure" => "pressure",
        "illuminance" => "illuminance",
        "carbon_dioxide" => "co2",
        "voltage" => "voltage",
        "current" => "current",
        "power" => "power",
        "energy" => "energy",
        _ => return None,
    })
}

fn kind_from_unit(unit: &str) -> Option<&'static str> {
    match unit.to_lowercase().as_str() {
        "°c" | "°f" => Some("temperature"),
        "lx" => Some("illuminance"),
        "hpa" | "mbar" => Some("pressure"),
        _ => None,
    }
}

/// Type de mesure d'après un nom de topic ou d'entité (`…/temperature`).
fn kind_from_name(name: &str) -> Option<&'static str> {
    suggest_kind(name.rsplit(['/', '_', '-']).next().unwrap_or(name)).filter(|k| *k != "position")
}

/// Chemin JSON d'un modèle de valeur simple : `{{ value_json.a.b }}`,
/// `{{ value_json['a'] | float }}`… ; `Ok(None)` pour `{{ value }}`.
fn template_path(template: &str) -> Result<Option<String>, ()> {
    let inner = template
        .trim()
        .strip_prefix("{{")
        .and_then(|t| t.strip_suffix("}}"))
        .ok_or(())?
        .trim();
    let mut parts = inner.split('|').map(str::trim);
    let expr = parts.next().ok_or(())?;
    for filter in parts {
        let name = filter.split('(').next().unwrap_or_default().trim();
        if !matches!(name, "float" | "int" | "round" | "is_defined" | "default") {
            return Err(());
        }
    }
    if expr == "value" {
        return Ok(None);
    }
    let mut rest = expr.strip_prefix("value_json").ok_or(())?;
    let mut segments = Vec::new();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('.') {
            let end = r
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | ':' | '-')))
                .unwrap_or(r.len());
            segments.push(&r[..end]);
            rest = &r[end..];
        } else if let Some(r) = rest.strip_prefix('[') {
            let end = r.find(']').ok_or(())?;
            segments.push(r[..end].trim().trim_matches(|c| c == '\'' || c == '"'));
            rest = &r[end + 1..];
        } else {
            return Err(());
        }
    }
    if segments.is_empty() || segments.iter().any(|s| s.is_empty() || s.contains('.')) {
        return Err(());
    }
    Ok(Some(segments.join(".")))
}

fn observe_ha_state(device: &mut Device, topic: &str, payload: &[u8], now: DateTime<Utc>) {
    device.last_seen = now;
    let (bindings, _) = device.proposed();
    for binding in bindings.iter().filter(|b| b.topic == topic) {
        record_samples(&mut device.samples, &binding.decoder, topic, payload);
    }
}

/// Décode un message et retient les valeurs ; renvoie les types obtenus.
fn record_samples(
    samples: &mut BTreeMap<String, Sample>,
    decoder: &DecoderConfig,
    topic: &str,
    payload: &[u8],
) -> Vec<String> {
    let Ok(outcome) = decode(decoder, topic, payload) else {
        return Vec::new();
    };
    outcome
        .values
        .into_iter()
        .map(|v| {
            let kind = v.kind.clone();
            samples.insert(
                v.kind.clone(),
                Sample {
                    kind: v.kind,
                    value: v.value,
                    unit: v.unit,
                },
            );
            kind
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Shelly, JSON et topics numériques
// ---------------------------------------------------------------------------

/// Préfixe d'un appareil Shelly Gen2/Gen3 (`<préfixe>/status/temperature:0`,
/// `<préfixe>/events/rpc`).
fn shelly_prefix(topic: &str) -> Option<&str> {
    if let Some(prefix) = topic.strip_suffix("/events/rpc") {
        return Some(prefix).filter(|p| !p.is_empty());
    }
    let (head, component) = topic.rsplit_once('/')?;
    let (name, _) = shelly_component(component)?;
    SHELLY_COMPONENTS
        .contains(&name)
        .then(|| head.strip_suffix("/status"))
        .flatten()
        .filter(|p| !p.is_empty())
}

/// Composant Shelly Gen2/Gen3 : `cover:1` → `("cover", 1)`.
fn shelly_component(component: &str) -> Option<(&str, u8)> {
    let (name, id) = component.split_once(':')?;
    Some((name, id.parse().ok()?))
}

/// Préfixe et numéro d'un volet Shelly Gen2/Gen3 (`<préfixe>/status/cover:0`).
fn shelly_cover_status(topic: &str) -> Option<(&str, u8)> {
    let (head, component) = topic.rsplit_once('/')?;
    let ("cover", id) = shelly_component(component)? else {
        return None;
    };
    let prefix = head.strip_suffix("/status").filter(|p| !p.is_empty())?;
    Some((prefix, id))
}

/// Préfixe et disponibilité d'un module Shelly (`<préfixe>/online`, `true`
/// ou `false`, retenu par le broker).
fn shelly_online<'a>(topic: &'a str, payload: &[u8]) -> Option<(&'a str, bool)> {
    let prefix = topic.strip_suffix("/online").filter(|p| !p.is_empty())?;
    match std::str::from_utf8(payload).ok()?.trim() {
        "true" => Some((prefix, true)),
        "false" => Some((prefix, false)),
        _ => None,
    }
}

/// Enregistre la disponibilité d'un module ; pendant un scan, un module en
/// ligne est interrogé une fois.
fn observe_online(inner: &mut Inner, prefix: &str, online: bool, scanning: bool, now: DateTime<Utc>) -> Vec<Probe> {
    if !inner.modules.contains_key(prefix) && inner.modules.len() >= MAX_DEVICES {
        return Vec::new();
    }
    let module = inner.modules.entry(prefix.to_string()).or_insert_with(|| ShellyModule {
        online,
        probed: false,
        model: None,
        status_ntf: None,
        enable_control: None,
        first_seen: now,
        last_seen: now,
    });
    module.online = online;
    module.last_seen = now;
    if !online || !scanning || module.probed {
        return Vec::new();
    }
    module.probed = true;
    if inner.pending_rpc.len() + Rpc::ALL.len() > MAX_PENDING_RPC {
        inner.pending_rpc.clear();
    }
    let topic = format!("{prefix}/rpc");
    Rpc::ALL
        .into_iter()
        .map(|rpc| {
            inner.next_rpc_id += 1;
            let id = inner.next_rpc_id;
            inner.pending_rpc.insert(id, (prefix.to_string(), rpc));
            let request = serde_json::json!({ "id": id, "src": RPC_SRC, "method": rpc.method() });
            Probe {
                topic: topic.clone(),
                payload: request.to_string().into_bytes(),
            }
        })
        .collect()
}

/// Réponse d'un module à une requête du scan (`{"id", "result"}` ou
/// `{"id", "error"}`, ignorée).
fn observe_rpc_reply(inner: &mut Inner, reply: &Value, now: DateTime<Utc>) {
    let Some((prefix, rpc)) = reply
        .get("id")
        .and_then(Value::as_u64)
        .and_then(|id| inner.pending_rpc.remove(&id))
    else {
        return;
    };
    let Some(result) = reply.get("result").and_then(Value::as_object) else {
        return;
    };
    match rpc {
        Rpc::Status => {
            for (component, status) in result {
                if let (Some(("cover", id)), Some(status)) = (shelly_component(component), status.as_object()) {
                    observe_cover(inner, &prefix, id, status, false, now);
                }
            }
        }
        Rpc::MqttConfig => {
            if let Some(module) = inner.modules.get_mut(&prefix) {
                module.status_ntf = result.get("status_ntf").and_then(Value::as_bool);
                module.enable_control = result.get("enable_control").and_then(Value::as_bool);
            }
        }
        Rpc::DeviceInfo => {
            if let Some(module) = inner.modules.get_mut(&prefix) {
                module.model = text(result, &["app", "model"]).map(truncate_name);
            }
        }
    }
}

/// Un module est-il déjà utilisé par un équipement (capteur lié, volet,
/// prise ou portail commandé) ?
fn module_in_use(prefix: &str, is_bound: &impl Fn(&str) -> bool, is_controlled: &impl Fn(&str) -> bool) -> bool {
    is_bound(&format!("{prefix}/online"))
        || [
            "rpc",
            "command/cover:0",
            "status/cover:0",
            "command/switch:0",
            "status/switch:0",
        ]
        .iter()
        .any(|t| is_controlled(&format!("{prefix}/{t}")))
}

fn upsert_binding(
    inner: &mut Inner,
    key_source: &str,
    source: Source,
    group: &str,
    binding: ProposedBinding,
    payload: &[u8],
    now: DateTime<Utc>,
) {
    let key = key_of(key_source, group);
    let exists = inner.devices.contains_key(&key);
    let mut samples = BTreeMap::new();
    let kinds = record_samples(&mut samples, &binding.decoder, &binding.sample_topic, payload);
    if kinds.is_empty() && !exists {
        return;
    }
    let device = inner.device(&key, || Device::new(source, humanize(group), now));
    device.last_seen = now;
    device.samples.extend(samples);
    let entry = device.bindings.entry(binding.topic.clone()).or_insert(binding);
    for kind in kinds {
        if !entry.kinds.contains(&kind) {
            entry.kinds.push(kind);
        }
    }
    entry.kinds.sort();
}

fn auto_binding(topic: &str, include_subtopics: bool, sample_topic: &str) -> ProposedBinding {
    ProposedBinding {
        topic: topic.to_string(),
        include_subtopics,
        decoder: DecoderConfig::Auto { kind: None },
        kinds: Vec::new(),
        stale_after_seconds: None,
        offline_after_seconds: None,
        sample_topic: sample_topic.to_string(),
    }
}

fn observe_shelly(inner: &mut Inner, prefix: &str, topic: &str, payload: &[u8], now: DateTime<Utc>) {
    let binding = auto_binding(prefix, true, topic);
    upsert_binding(inner, "shelly", Source::Shelly, prefix, binding, payload, now);
}

fn observe_cover(
    inner: &mut Inner,
    prefix: &str,
    id: u8,
    status: &Map<String, Value>,
    from_status_topic: bool,
    now: DateTime<Utc>,
) {
    let key = key_of("shelly-cover", &format!("{prefix}/cover:{id}"));
    let device = inner.device(&key, || {
        // Modules à deux volets (Pro Dual Cover) : cover:0, cover:1.
        let name = match id {
            0 => humanize(prefix),
            _ => truncate_name(format!("{} {}", humanize(prefix), id + 1)),
        };
        let mut device = Device::new(Source::Shelly, name, now);
        device.cover = Some(Cover {
            prefix: prefix.to_string(),
            id,
            status_seen: false,
            pos_control: None,
            state: None,
            position: None,
        });
        device
    });
    device.last_seen = now;
    if let Some(cover) = &mut device.cover {
        cover.status_seen |= from_status_topic;
        cover.update(status);
    }
}

fn observe_json(inner: &mut Inner, topic: &str, payload: &[u8], now: DateTime<Utc>) {
    // Messages de pilotage et d'administration (Zigbee2MQTT…) : jamais des mesures.
    if topic.contains("/bridge/") || topic.ends_with("/set") || topic.ends_with("/get") {
        return;
    }
    let binding = auto_binding(topic, false, topic);
    upsert_binding(inner, "json", Source::Json, topic, binding, payload, now);
}

fn observe_numeric(inner: &mut Inner, topic: &str, payload: &[u8], now: DateTime<Utc>) {
    let Some((parent, last)) = topic.rsplit_once('/') else {
        return;
    };
    let Some(kind) = kind_from_name(last) else { return };
    let Some(value) = std::str::from_utf8(payload).ok().and_then(parse_plain_number) else {
        return;
    };
    if validate_value(kind, value, None, None).is_err() {
        return;
    }
    let binding = ProposedBinding {
        topic: topic.to_string(),
        include_subtopics: false,
        decoder: DecoderConfig::Number {
            kind: kind.to_string(),
            unit: None,
            scale: None,
            offset: None,
            min: None,
            max: None,
        },
        kinds: Vec::new(),
        stale_after_seconds: None,
        offline_after_seconds: None,
        sample_topic: topic.to_string(),
    };
    upsert_binding(inner, "topics", Source::Topics, parent, binding, payload, now);
}

/// Nom lisible d'après un topic : segments techniques retirés.
fn humanize(topic: &str) -> String {
    const TECHNICAL: &[&str] = &[
        "status", "sensor", "sensors", "stat", "tele", "state", "events", "shellies",
    ];
    let words: Vec<String> = topic
        .split('/')
        .filter(|s| !s.is_empty() && !TECHNICAL.contains(&s.to_lowercase().as_str()))
        .map(|s| s.replace(['_', '-'], " "))
        .collect();
    let name = if words.is_empty() {
        topic.to_string()
    } else {
        words.join(" ")
    };
    truncate_name(name)
}

fn truncate_name(name: String) -> String {
    if name.chars().count() > MAX_NAME_CHARS {
        name.chars().take(MAX_NAME_CHARS).collect()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> DiscoveryService {
        DiscoveryService::default()
    }

    fn observe(s: &DiscoveryService, topic: &str, payload: &str) {
        s.observe(topic, payload.as_bytes(), "homeassistant", Utc::now());
    }

    fn unbound(_: &str) -> bool {
        false
    }

    #[test]
    fn home_assistant_entities_are_grouped_per_device() {
        let s = service();
        let dev = r#""dev":{"ids":["0x00158d0001"],"name":"Capteur bureau","mf":"Aqara","mdl":"WSDCGQ11LM"}"#;
        observe(
            &s,
            "homeassistant/sensor/0x00158d0001/temperature/config",
            &format!(
                r#"{{"~":"zigbee2mqtt/bureau","stat_t":"~","dev_cla":"temperature","unit_of_meas":"°C","val_tpl":"{{{{ value_json.temperature }}}}",{dev}}}"#
            ),
        );
        observe(
            &s,
            "homeassistant/sensor/0x00158d0001/humidity/config",
            &format!(
                r#"{{"state_topic":"zigbee2mqtt/bureau","device_class":"humidity","unit_of_measurement":"%","value_template":"{{{{ value_json['humidity'] | float }}}}",{dev}}}"#
            ),
        );
        observe(
            &s,
            "homeassistant/sensor/0x00158d0001/linkquality/config",
            &format!(
                r#"{{"state_topic":"zigbee2mqtt/bureau","unit_of_measurement":"lqi","value_template":"{{{{ value_json.linkquality }}}}",{dev}}}"#
            ),
        );
        observe(
            &s,
            "zigbee2mqtt/bureau",
            r#"{"temperature":21.4,"humidity":48,"linkquality":90}"#,
        );

        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1);
        let d = &found[0];
        assert_eq!(d.source, Source::HomeAssistant);
        assert_eq!(d.name, "Capteur bureau");
        assert_eq!(d.manufacturer.as_deref(), Some("Aqara"));
        assert!(d.issues.is_empty(), "{:?}", d.issues);
        assert_eq!(d.bindings.len(), 1);
        let b = &d.bindings[0];
        assert_eq!(b.topic, "zigbee2mqtt/bureau");
        assert_eq!(b.kinds, ["humidity", "temperature"]);
        let DecoderConfig::Json { fields, .. } = &b.decoder else {
            panic!("décodage JSON attendu")
        };
        assert!(fields.iter().all(|f| f.optional));
        let kinds: Vec<&str> = d.samples.iter().map(|x| x.kind.as_str()).collect();
        assert_eq!(kinds, ["humidity", "temperature"]);
        assert!(s.snapshot(|t| t == "zigbee2mqtt/bureau", unbound)[0].configured);

        // Annonces retirées (payload vide) : l'appareil disparaît.
        observe(&s, "homeassistant/sensor/0x00158d0001/temperature/config", "");
        observe(&s, "homeassistant/sensor/0x00158d0001/humidity/config", "");
        assert!(s.snapshot(unbound, unbound).is_empty());
    }

    #[test]
    fn raw_values_and_unsupported_templates() {
        let s = service();
        observe(
            &s,
            "homeassistant/sensor/esp-salon/temp/config",
            r#"{"name":"Salon température","state_topic":"esp-salon/sensor/temp/state","unit_of_measurement":"°C","device":{"identifiers":"esp-salon","name":"ESP salon"}}"#,
        );
        observe(
            &s,
            "homeassistant/sensor/esp-salon/hum/config",
            r#"{"name":"Salon humidité","state_topic":"esp-salon/sensor/hum/state","device_class":"humidity","value_template":"{{ (value | float) * 100 }}","device":{"identifiers":"esp-salon","name":"ESP salon"}}"#,
        );
        observe(&s, "esp-salon/sensor/temp/state", "20.5");
        let d = &s.snapshot(unbound, unbound)[0];
        assert_eq!(d.bindings.len(), 1);
        assert!(matches!(&d.bindings[0].decoder, DecoderConfig::Number { kind, .. } if kind == "temperature"));
        assert_eq!(d.samples[0].value, 20.5);
        assert_eq!(d.issues.len(), 1);
        assert!(
            d.issues[0].contains("modèle de valeur non pris en charge"),
            "{:?}",
            d.issues
        );
    }

    #[test]
    fn value_templates() {
        assert_eq!(template_path("{{ value }}"), Ok(None));
        assert_eq!(template_path("{{value|float}}"), Ok(None));
        assert_eq!(
            template_path("{{ value_json.temperature }}"),
            Ok(Some("temperature".into()))
        );
        assert_eq!(
            template_path("{{ value_json['AM2301'].Temperature | round(1) }}"),
            Ok(Some("AM2301.Temperature".into()))
        );
        assert_eq!(
            template_path(r#"{{ value_json["temperature:0"].tC }}"#),
            Ok(Some("temperature:0.tC".into()))
        );
        assert_eq!(template_path("{{ value_json.list[0] }}"), Ok(Some("list.0".into())));
        assert!(template_path("{{ value_json.t * 10 }}").is_err());
        assert!(template_path("{{ value_json.t | multiply(10) }}").is_err());
        assert!(template_path("{% if value %}1{% endif %}").is_err());
    }

    #[test]
    fn shelly_gen2_devices_are_bound_to_their_prefix() {
        let s = service();
        observe(
            &s,
            "ShellyHTG3/bureau/status/temperature:0",
            r#"{"id":0,"tC":19.8,"tF":67.6}"#,
        );
        observe(&s, "ShellyHTG3/bureau/status/humidity:0", r#"{"id":0,"rh":51.2}"#);
        observe(
            &s,
            "ShellyHTG3/bureau/status/devicepower:0",
            r#"{"id":0,"battery":{"V":5.9,"percent":88},"external":{"present":false}}"#,
        );
        observe(&s, "ShellyHTG3/bureau/online", "true");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.source, Source::Shelly);
        assert_eq!(d.name, "ShellyHTG3 bureau");
        assert_eq!(d.bindings.len(), 1);
        assert_eq!(d.bindings[0].topic, "ShellyHTG3/bureau");
        assert!(d.bindings[0].include_subtopics);
        assert_eq!(d.bindings[0].kinds, ["battery", "humidity", "temperature"]);
        assert_eq!(d.bindings[0].stale_after_seconds, None, "délais par défaut");
        // Une liaison existante sur le préfixe couvre les topics de statut.
        assert!(s.snapshot(|t| t.starts_with("ShellyHTG3/bureau/"), unbound)[0].configured);
    }

    #[test]
    fn shelly_smoke_detectors_wake_up_once_a_day() {
        let s = service();
        // Alarme : seule la notification RPC est garantie, le statut générique
        // dépend d'une option du module.
        observe(
            &s,
            "detecteurs/cuisine/events/rpc",
            r#"{"src":"shellyplussmoke-441793cc9d30","dst":"detecteurs/cuisine/events","method":"NotifyStatus",
                "params":{"ts":1761555600.5,"smoke:0":{"id":0,"alarm":true}}}"#,
        );
        observe(
            &s,
            "detecteurs/cuisine/status/smoke:0",
            r#"{"id":0,"alarm":true,"mute":false}"#,
        );
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.source, Source::Shelly);
        assert_eq!(d.name, "detecteurs cuisine");
        assert!(d.shutter.is_none());
        let b = &d.bindings[0];
        assert_eq!((b.topic.as_str(), b.include_subtopics), ("detecteurs/cuisine", true));
        assert_eq!(b.kinds, ["smoke"]);
        assert_eq!(
            d.samples[0],
            Sample {
                kind: "smoke".into(),
                value: 1.0,
                unit: String::new()
            }
        );
        // Période de réveil inconnue : une fois par jour, réglage d'usine.
        assert_eq!(b.stale_after_seconds, Some(95_040), "26 h 24 min");
        assert_eq!(b.offline_after_seconds, Some(181_440), "50 h 24 min");

        // Réveil périodique : statut complet avec la période de réveil réglée.
        observe(
            &s,
            "detecteurs/cuisine/events/rpc",
            r#"{"src":"shellyplussmoke-441793cc9d30","method":"NotifyFullStatus","params":{"ts":1761600000.1,
                "smoke:0":{"id":0,"alarm":false,"mute":false},
                "devicepower:0":{"id":0,"battery":{"V":2.98,"percent":93},"external":{"present":false}},
                "sys":{"wakeup_period":43200}}}"#,
        );
        let d = &s.snapshot(unbound, unbound)[0];
        assert_eq!(d.bindings[0].kinds, ["battery", "smoke"]);
        assert_eq!(d.samples.iter().find(|x| x.kind == "smoke").unwrap().value, 0.0);
        assert_eq!(d.bindings[0].stale_after_seconds, Some(47_520));
        assert_eq!(d.bindings[0].offline_after_seconds, Some(90_720));
    }

    #[test]
    fn sleep_thresholds_are_never_stricter_than_defaults() {
        let mut d = Device::new(Source::Shelly, "H&T".into(), Utc::now());
        assert_eq!(d.sleep_thresholds(), None);
        d.wakeup_period = Some(600);
        assert_eq!(d.sleep_thresholds(), Some((7200, 21_600)));
        d.wakeup_period = Some(30 * 86_400);
        assert_eq!(d.sleep_thresholds(), Some((7 * 86_400, 30 * 86_400)));
    }

    #[test]
    fn shelly_covers_are_proposed_as_shutters() {
        let s = service();
        observe(
            &s,
            "shellyshutter/cuisine/status/cover:0",
            r#"{"id":0,"source":"limit_switch","state":"stopped","apower":0.0,"voltage":231.4,"current":0.0,
                "aenergy":{"total":1.2},"temperature":{"tC":41.3,"tF":106.4},"pos_control":true,
                "last_direction":"open","current_pos":42}"#,
        );
        observe(&s, "shellyshutter/cuisine/online", "true");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.source, Source::Shelly);
        assert_eq!(d.name, "shellyshutter cuisine");
        assert!(d.bindings.is_empty());
        assert!(d.issues.is_empty(), "{:?}", d.issues);
        let shutter = d.shutter.as_ref().expect("volet proposé");
        assert_eq!(shutter.state.as_deref(), Some("stopped"));
        assert_eq!(shutter.position, Some(42.0));
        assert!(shutter.capabilities.position);
        let cfg = &shutter.config;
        assert_eq!(
            cfg.command_topic.as_deref(),
            Some("shellyshutter/cuisine/command/cover:0")
        );
        assert_eq!(cfg.state_topic.as_deref(), Some("shellyshutter/cuisine/status/cover:0"));
        assert!(crate::devices::shutter::validate(cfg).is_empty());
        // Le statut publié par le module est interprété par la configuration proposée.
        let report =
            crate::devices::shutter::parse_state(cfg, br#"{"id":0,"state":"opening","current_pos":60}"#).unwrap();
        assert_eq!(report.position, Some(60.0));
        assert!(s.snapshot(unbound, |t| t == "shellyshutter/cuisine/command/cover:0")[0].configured);
        assert!(
            !s.snapshot(|_| true, unbound)[0].configured,
            "liaison de mesure sans effet"
        );
    }

    #[test]
    fn shelly_covers_are_found_from_rpc_notifications() {
        let s = service();
        observe(
            &s,
            "volets/pro/events/rpc",
            r#"{"src":"shellypro2cover-abc","dst":"volets/pro/events","method":"NotifyStatus",
                "params":{"ts":1730000000.5,"cover:1":{"id":1,"state":"closing"},"input:0":{"id":0,"state":false}}}"#,
        );
        observe(
            &s,
            "volets/pro/events/rpc",
            r#"{"method":"NotifyStatus","params":{"cover:1":{"id":1,"pos_control":false,"current_pos":null}}}"#,
        );
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.name, "volets pro 2");
        let shutter = d.shutter.as_ref().unwrap();
        assert_eq!(shutter.state.as_deref(), Some("closing"));
        assert_eq!(shutter.position, None);
        assert!(!shutter.capabilities.position, "volet non calibré");
        assert_eq!(
            shutter.config.command_topic.as_deref(),
            Some("volets/pro/command/cover:1")
        );
        assert_eq!(d.issues.len(), 2, "{:?}", d.issues);
        assert!(d.issues[0].contains("Generic status update"), "{:?}", d.issues);

        // Le statut générique arrive ensuite : le retour d'état est disponible.
        observe(
            &s,
            "volets/pro/status/cover:1",
            r#"{"id":1,"state":"closed","pos_control":false}"#,
        );
        let d = &s.snapshot(unbound, unbound)[0];
        assert_eq!(d.issues.len(), 1, "{:?}", d.issues);
        assert_eq!(d.shutter.as_ref().unwrap().state.as_deref(), Some("closed"));
    }

    fn observe_now(s: &DiscoveryService, topic: &str, payload: &str) -> Vec<Probe> {
        s.observe(topic, payload.as_bytes(), "homeassistant", Utc::now())
    }

    /// Réponse d'un module à la requête `method` d'un scan.
    fn reply(s: &DiscoveryService, probes: &[Probe], method: &str, body: Value) {
        let request = probes
            .iter()
            .map(|p| serde_json::from_slice::<Value>(&p.payload).unwrap())
            .find(|r| r["method"] == method)
            .expect("requête envoyée");
        let mut msg = serde_json::json!({ "id": request["id"], "src": "shellyplus2pm-a8032ab12345", "dst": RPC_SRC });
        msg.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        observe(s, &format!("{RPC_SRC}/rpc"), &msg.to_string());
    }

    #[test]
    fn online_shelly_modules_are_probed_during_a_scan() {
        let s = service();
        assert!(
            observe_now(&s, "shellyshutter/terrasse/online", "true").is_empty(),
            "aucune requête hors scan"
        );
        s.start_scan();
        let probes = observe_now(&s, "shellyshutter/terrasse/online", "true");
        let methods: Vec<Value> = probes
            .iter()
            .map(|p| {
                assert_eq!(p.topic, "shellyshutter/terrasse/rpc");
                let request: Value = serde_json::from_slice(&p.payload).unwrap();
                assert_eq!(request["src"], RPC_SRC);
                assert!(request["id"].is_u64());
                request["method"].clone()
            })
            .collect();
        assert_eq!(methods, ["Shelly.GetDeviceInfo", "MQTT.GetConfig", "Shelly.GetStatus"]);
        assert!(
            observe_now(&s, "shellyshutter/terrasse/online", "true").is_empty(),
            "une seule fois par scan"
        );
        assert!(s.snapshot(unbound, unbound).is_empty(), "rien avant la réponse");

        // Volet immobile, sans « Generic status update over MQTT » : trouvé
        // par la réponse du module, avec son état.
        let result = |r: Value| serde_json::json!({ "result": r });
        reply(
            &s,
            &probes,
            "Shelly.GetDeviceInfo",
            result(
                serde_json::json!({"name":null,"id":"shellyplus2pm-a8032ab12345","model":"SNSW-102P16EU","gen":2,"app":"Plus2PM","profile":"cover"}),
            ),
        );
        reply(
            &s,
            &probes,
            "MQTT.GetConfig",
            result(
                serde_json::json!({"enable":true,"topic_prefix":"shellyshutter/terrasse","rpc_ntf":true,"status_ntf":false,"enable_rpc":true,"enable_control":true}),
            ),
        );
        reply(
            &s,
            &probes,
            "Shelly.GetStatus",
            result(serde_json::json!({
                "sys":{"uptime":1234},
                "input:0":{"id":0,"state":false},
                "cover:0":{"id":0,"source":"init","state":"closed","apower":0.0,"current_pos":0,"pos_control":true}
            })),
        );
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.name, "shellyshutter terrasse");
        assert_eq!(d.model.as_deref(), Some("Plus2PM"));
        assert_eq!(d.manufacturer.as_deref(), Some("Shelly"));
        let shutter = d.shutter.as_ref().expect("volet proposé");
        assert_eq!(shutter.state.as_deref(), Some("closed"));
        assert_eq!(shutter.position, Some(0.0));
        assert!(shutter.capabilities.position);
        assert_eq!(d.issues.len(), 1, "{:?}", d.issues);
        assert!(d.issues[0].contains("Generic status update"), "{:?}", d.issues);

        // Nouveau scan après correction de l'option : plus d'avertissement,
        // même sans statut reçu pendant le scan ; commandes désactivées signalées.
        s.start_scan();
        let probes = observe_now(&s, "shellyshutter/terrasse/online", "true");
        assert_eq!(probes.len(), 3);
        reply(
            &s,
            &probes,
            "MQTT.GetConfig",
            result(serde_json::json!({"status_ntf":true,"enable_control":false})),
        );
        reply(
            &s,
            &probes,
            "Shelly.GetStatus",
            serde_json::json!({"error":{"code":-103,"message":"Resource unavailable"}}),
        );
        let d = &s.snapshot(unbound, unbound)[0];
        assert_eq!(d.issues.len(), 1, "{:?}", d.issues);
        assert!(d.issues[0].contains("Enable MQTT Control"), "{:?}", d.issues);
        // Réponse déjà reçue : ignorée.
        reply(
            &s,
            &probes,
            "MQTT.GetConfig",
            result(serde_json::json!({"status_ntf":false,"enable_control":true})),
        );
        assert!(s.snapshot(unbound, unbound)[0].issues[0].contains("Enable MQTT Control"));
    }

    #[test]
    fn offline_shelly_modules_are_reported() {
        let s = service();
        s.start_scan();
        assert!(
            observe_now(&s, "shellyshutter/escalier/online", "false").is_empty(),
            "module hors ligne jamais interrogé"
        );
        observe(&s, "autre/module/online", "1");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(d.source, Source::Shelly);
        assert_eq!(d.name, "shellyshutter escalier");
        assert!(d.shutter.is_none());
        // Ajoutable malgré tout : liaison sur le préfixe, délais d'appareil en sommeil.
        assert_eq!(d.bindings.len(), 1, "{:?}", d.bindings);
        let b = &d.bindings[0];
        assert_eq!(
            (b.topic.as_str(), b.include_subtopics),
            ("shellyshutter/escalier", true)
        );
        assert_eq!(b.stale_after_seconds, Some(95_040));
        assert_eq!(d.issues.len(), 1, "{:?}", d.issues);
        assert!(d.issues[0].contains("hors ligne"), "{:?}", d.issues);
        assert!(!d.configured);
        assert!(s.snapshot(unbound, |t| t == "shellyshutter/escalier/command/cover:0")[0].configured);

        // De retour en ligne : interrogé, plus signalé.
        assert_eq!(observe_now(&s, "shellyshutter/escalier/online", "true").len(), 3);
        assert!(s.snapshot(unbound, unbound).is_empty());

        // Volet connu dont le module se déconnecte : l'avertissement porte sur le volet.
        observe(
            &s,
            "shellyshutter/escalier/status/cover:0",
            r#"{"id":0,"state":"open","current_pos":100,"pos_control":true}"#,
        );
        observe(&s, "shellyshutter/escalier/online", "false");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].shutter.is_some());
        assert_eq!(found[0].issues.len(), 1, "{:?}", found[0].issues);
        assert!(found[0].issues[0].contains("hors ligne"));

        // Capteur sur batterie endormi : pas d'avertissement.
        observe(
            &s,
            "ShellyHTG3/bureau/status/temperature:0",
            r#"{"id":0,"tC":19.8,"tF":67.6}"#,
        );
        observe(&s, "ShellyHTG3/bureau/online", "false");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 2, "{found:?}");
        let ht = found.iter().find(|d| d.name == "ShellyHTG3 bureau").unwrap();
        assert!(ht.issues.is_empty(), "{:?}", ht.issues);
    }

    #[test]
    fn json_and_numeric_topics() {
        let s = service();
        observe(
            &s,
            "zigbee2mqtt/cuisine",
            r#"{"temperature":22.1,"humidity":40,"linkquality":80}"#,
        );
        observe(&s, "zigbee2mqtt/bridge/info", r#"{"temperature":1}"#);
        observe(&s, "zigbee2mqtt/prise", r#"{"state":"ON","linkquality":80}"#);
        observe(&s, "shellies/shellyht-ABC123/sensor/temperature", "18.25");
        observe(&s, "shellies/shellyht-ABC123/sensor/humidity", "60");
        observe(&s, "shellies/shellyht-ABC123/sensor/battery", "250");
        observe(&s, "maison/volet/position", "50");
        let found = s.snapshot(unbound, unbound);
        assert_eq!(found.len(), 2, "{found:?}");
        let gen1 = found.iter().find(|d| d.source == Source::Topics).unwrap();
        assert_eq!(gen1.name, "shellyht ABC123");
        let topics: Vec<&str> = gen1.bindings.iter().map(|b| b.topic.as_str()).collect();
        assert_eq!(
            topics,
            [
                "shellies/shellyht-ABC123/sensor/humidity",
                "shellies/shellyht-ABC123/sensor/temperature"
            ],
            "batterie à 250 % écartée"
        );
        let json = found.iter().find(|d| d.source == Source::Json).unwrap();
        assert_eq!(json.bindings[0].topic, "zigbee2mqtt/cuisine");
        assert_eq!(json.bindings[0].kinds, ["humidity", "temperature"]);
    }

    #[test]
    fn device_count_is_bounded() {
        let s = service();
        for i in 0..MAX_DEVICES + 10 {
            observe(&s, &format!("capteurs/{i}/temperature"), "20");
        }
        assert_eq!(s.snapshot(unbound, unbound).len(), MAX_DEVICES);
    }

    #[test]
    fn scan_window() {
        let s = service();
        assert!(!s.scanning());
        let end = s.start_scan();
        assert!(s.scanning());
        assert_eq!(s.scan_ends_at(), Some(end));
    }
}
