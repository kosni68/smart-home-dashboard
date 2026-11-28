//! Export et import de toute la configuration dans un fichier JSON :
//! paramètres, pièces, équipements et liaisons MQTT, caméras, règles d'alerte,
//! scénarios, plans de la maison (images comprises) et capteurs écartés de la
//! découverte.
//!
//! Les identifiants sont conservés : les références entre éléments
//! (scénarios, plans, énergie, commande vocale...) restent valides, et un
//! élément réimporté sur la même installation est mis à jour sans perdre son
//! historique. Deux modes : « remplacer » (les éléments absents du fichier
//! sont supprimés, section par section) et « fusionner » (ajout et mise à jour
//! seulement). Les sections absentes du fichier ou non retenues ne sont pas
//! modifiées. L'import est validé dans son ensemble puis appliqué dans une
//! seule transaction ; un aperçu (`dry_run`) en présente l'effet sans rien
//! modifier.
//!
//! Jamais exportés : comptes et sessions, historique (mesures, journal,
//! alertes, vidéos) et mode de la maison. Les secrets enregistrés depuis
//! l'interface (mot de passe MQTT, jeton des notifications push, identifiants
//! des caméras) ne le sont que sur demande, chiffrés par une phrase de passe
//! ([`crypto::seal_with_passphrase`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sqlx::{PgPool, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    alerts::{self, AlertRuleInput},
    automation::{self, CameraFeatures, Definition, ValidationContext},
    cameras::{self, CameraInput, Credentials},
    crypto::{self, Sealed},
    devices::{self, BindingInput, DeviceInput, gate::is_gate_kind},
    error::{AppError, AppResult, FieldError},
    events::{Category, NewEvent, Severity},
    floor_plans::{self, ItemKind, PlanInput, PlanItem},
    mqtt::PASSWORD_SECRET_KEY,
    push,
    rooms::{self, RoomInput},
    sensors::{decoder::DecoderConfig, kinds::validate_kind_name},
    settings::{Section, Settings, apply_section, section_value, validate_section},
    state::AppState,
    sun,
};

mod export;
pub use export::*;
mod import;
pub use import::*;
mod checks;
use checks::*;
mod apply;
use apply::*;
#[cfg(test)]
mod tests;

pub const FORMAT: &str = "smart-home-dashboard/config";
pub const FORMAT_VERSION: u64 = 1;
/// Donnée associée au chiffré des secrets.
const SECRETS_CONTEXT: &str = "smart-home-dashboard/config/secrets";
/// Nombre maximal d'éléments par section.
const MAX_ENTRIES: usize = 2_000;

/// Sections du fichier, dans l'ordre d'application.
pub const SECTIONS: [&str; 8] = [
    "settings",
    "rooms",
    "devices",
    "cameras",
    "alert_rules",
    "automations",
    "floor_plans",
    "discovery_ignored",
];

// ---------------------------------------------------------------------------
// Format du fichier
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ConfigFile {
    pub format: &'static str,
    pub version: u64,
    pub exported_at: DateTime<Utc>,
    pub app_version: &'static str,
    pub settings: Map<String, Value>,
    pub rooms: Vec<RoomEntry>,
    pub devices: Vec<DeviceEntry>,
    pub cameras: Vec<CameraEntry>,
    pub alert_rules: Vec<AlertRuleEntry>,
    pub automations: Vec<AutomationEntry>,
    pub floor_plans: Vec<FloorPlanEntry>,
    pub discovery_ignored: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Sealed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomEntry {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub id: Uuid,
    #[serde(default)]
    pub room_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "empty_object")]
    pub capabilities: Value,
    #[serde(default = "empty_object")]
    pub config: Value,
    #[serde(default)]
    pub bindings: Vec<BindingEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingEntry {
    pub id: Uuid,
    pub topic: String,
    #[serde(default)]
    pub include_subtopics: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub decoder: Value,
    #[serde(default)]
    pub stale_after_seconds: Option<i32>,
    #[serde(default)]
    pub offline_after_seconds: Option<i32>,
}

/// Caméra ; les URL ne contiennent jamais d'identifiants.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraEntry {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub room_id: Option<Uuid>,
    pub stream_url: String,
    #[serde(default)]
    pub substream_url: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_protocol")]
    pub protocol: String,
    #[serde(default = "default_transcode")]
    pub transcode: String,
    #[serde(default)]
    pub always_on: bool,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub onvif_enabled: bool,
    #[serde(default = "default_onvif_port")]
    pub onvif_port: i32,
    #[serde(default)]
    pub motion_detection: bool,
    #[serde(default = "default_motion_sensitivity")]
    pub motion_sensitivity: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertRuleEntry {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub device_id: Option<Uuid>,
    #[serde(default)]
    pub camera_id: Option<Uuid>,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub measurement_kind: Option<String>,
    #[serde(default)]
    pub hysteresis: Option<f64>,
    #[serde(default)]
    pub delay_seconds: i32,
    #[serde(default = "default_severity")]
    pub severity: String,
    #[serde(default)]
    pub renotify_after_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationEntry {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    pub definition: Value,
    #[serde(default = "default_interval")]
    pub min_interval_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FloorPlanEntry {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub items: Vec<PlanItem>,
    #[serde(default)]
    pub image: Option<PlanImage>,
}

/// Image d'un plan, encodée en Base64.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanImage {
    pub content_type: String,
    pub data: String,
}

/// Secrets enregistrés depuis l'interface (contenu chiffré du fichier).
/// Volontairement sans `Debug`.
#[derive(Default, Serialize, Deserialize)]
struct SecretBundle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mqtt_password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push_token: Option<String>,
    #[serde(default)]
    cameras: BTreeMap<Uuid, Credentials>,
}

fn default_true() -> bool {
    true
}
fn empty_object() -> Value {
    json!({})
}
fn default_protocol() -> String {
    "auto".into()
}
fn default_transcode() -> String {
    "none".into()
}
fn default_onvif_port() -> i32 {
    i32::from(cameras::onvif::DEFAULT_PORT)
}
fn default_motion_sensitivity() -> i32 {
    cameras::motion::DEFAULT_SENSITIVITY
}
fn default_severity() -> String {
    "warning".into()
}
fn default_interval() -> i32 {
    300
}
