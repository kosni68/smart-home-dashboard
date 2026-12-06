//! Climatiseurs pilotés en MQTT par le module Faikin (projet ESP32-Faikin,
//! unités Daikin) : configuration, lecture des messages, commandes et
//! confirmation par retour d'état.
//!
//! Pour un module nommé `GuestAC`, le firmware publie :
//! - `state/GuestAC/status` (retenu) : état complet, à chaque changement d'un
//!   réglage (télécommande infrarouge comprise) et sur demande
//!   (`command/GuestAC/status`) ;
//! - `Faikin/GuestAC` : relevé périodique (60 s par défaut) ; une valeur qui a
//!   varié pendant la période y figure sous la forme `[min, moyenne, max]` et
//!   un booléen sous la forme de la fraction du temps où il était vrai ;
//! - `state/GuestAC` (retenu) : présence du module (`{"up": false}` à la
//!   déconnexion) ;
//! - `error/GuestAC/control` : réglage refusé par le module.
//!
//! Une commande est un objet JSON publié sur `command/GuestAC`, par exemple
//! `{"power":true,"mode":"H","temp":21.5,"fan":"A"}`. Le module ne publie
//! l'état complet qu'une fois le réglage appliqué par le climatiseur : une
//! demande d'état suit chaque commande pour obtenir la confirmation même si
//! rien n'a changé.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{COMMAND_COLUMNS, CommandPublisher, CommandRecord, list_devices};
use crate::{
    error::{AppError, AppResult, FieldError},
    events::{Category, NewEvent, Severity},
    mqtt::{
        InboundMessage,
        diagnostics::{BindingResult, BindingResultStatus},
        topic::{topic_matches, validate_filter, validate_topic_name},
    },
    state::AppState,
    storage::persister::MeasurementRow,
};

/// Type d'équipement des climatiseurs.
pub const KIND: &str = "climate";

/// Nom de la commande enregistrée dans l'historique des commandes.
pub const COMMAND: &str = "climate";

/// Écart toléré entre la consigne demandée et la consigne rapportée (le
/// module arrondit au demi-degré, voire au degré selon la liaison).
const TARGET_TOLERANCE: f64 = 0.5;

/// Intervalle minimal entre deux mesures enregistrées d'un même type (le
/// relevé périodique du module arrive toutes les 60 s par défaut).
const RECORD_INTERVAL_SECONDS: i64 = 55;

// ---------------------------------------------------------------------------
// Réglages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClimateMode {
    Heat,
    Cool,
    Auto,
    Dry,
    Fan,
}

impl ClimateMode {
    /// Lettre utilisée par Faikin.
    fn letter(self) -> &'static str {
        match self {
            Self::Heat => "H",
            Self::Cool => "C",
            Self::Auto => "A",
            Self::Dry => "D",
            Self::Fan => "F",
        }
    }

    fn from_letter(letter: &str) -> Option<Self> {
        match letter {
            "H" => Some(Self::Heat),
            "C" => Some(Self::Cool),
            "A" => Some(Self::Auto),
            "D" => Some(Self::Dry),
            "F" => Some(Self::Fan),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Heat => "chauffage",
            Self::Cool => "refroidissement",
            Self::Auto => "automatique",
            Self::Dry => "déshumidification",
            Self::Fan => "ventilation seule",
        }
    }
}

/// Vitesse de ventilation : automatique, silencieuse (« nuit ») ou de 1 à 5.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum FanSpeed {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "quiet")]
    Quiet,
    #[serde(rename = "1")]
    Speed1,
    #[serde(rename = "2")]
    Speed2,
    #[serde(rename = "3")]
    Speed3,
    #[serde(rename = "4")]
    Speed4,
    #[serde(rename = "5")]
    Speed5,
}

impl FanSpeed {
    fn letter(self) -> &'static str {
        match self {
            Self::Auto => "A",
            Self::Quiet => "Q",
            Self::Speed1 => "1",
            Self::Speed2 => "2",
            Self::Speed3 => "3",
            Self::Speed4 => "4",
            Self::Speed5 => "5",
        }
    }

    fn from_letter(letter: &str) -> Option<Self> {
        match letter {
            "A" => Some(Self::Auto),
            "Q" => Some(Self::Quiet),
            "1" => Some(Self::Speed1),
            "2" => Some(Self::Speed2),
            "3" => Some(Self::Speed3),
            "4" => Some(Self::Speed4),
            "5" => Some(Self::Speed5),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "automatique",
            Self::Quiet => "silencieuse",
            Self::Speed1 => "1",
            Self::Speed2 => "2",
            Self::Speed3 => "3",
            Self::Speed4 => "4",
            Self::Speed5 => "5",
        }
    }
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClimateConfig {
    /// Réglages en JSON : `command/<nom>`.
    pub command_topic: Option<String>,
    /// État complet : `state/<nom>/status`.
    pub state_topic: Option<String>,
    /// Relevé périodique des températures : `Faikin/<nom>`.
    pub report_topic: Option<String>,
    /// Présence du module : `state/<nom>`.
    pub availability_topic: Option<String>,
    /// Réglage refusé : `error/<nom>/control`.
    pub error_topic: Option<String>,
    /// Plage de consigne proposée (°C).
    pub min_temperature: f64,
    pub max_temperature: f64,
    /// Pas de la consigne (°C).
    pub temperature_step: f64,
    pub confirmation_timeout_seconds: u32,
    pub min_command_interval_ms: u64,
    /// Températures, consigne et fréquence du compresseur conservées dans l'historique.
    pub record_measurements: bool,
}

impl Default for ClimateConfig {
    fn default() -> Self {
        Self {
            command_topic: None,
            state_topic: None,
            report_topic: None,
            availability_topic: None,
            error_topic: None,
            min_temperature: 16.0,
            max_temperature: 32.0,
            temperature_step: 0.5,
            confirmation_timeout_seconds: 30,
            min_command_interval_ms: 500,
            record_measurements: true,
        }
    }
}

/// Topics d'un module Faikin d'après son nom d'hôte (réglage `prefixapp` de
/// la bibliothèque RevK désactivé, comme par défaut).
pub fn faikin_config(hostname: &str) -> ClimateConfig {
    ClimateConfig {
        command_topic: Some(format!("command/{hostname}")),
        state_topic: Some(format!("state/{hostname}/status")),
        report_topic: Some(format!("Faikin/{hostname}")),
        availability_topic: Some(format!("state/{hostname}")),
        error_topic: Some(format!("error/{hostname}/control")),
        ..ClimateConfig::default()
    }
}

fn non_empty(topic: &Option<String>) -> Option<&str> {
    topic.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

pub fn validate(cfg: &ClimateConfig) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if let Some(t) = non_empty(&cfg.command_topic) {
        if let Err(e) = validate_topic_name(t) {
            errors.push(FieldError::new("config.command_topic", e));
        }
    }
    for (name, topic) in [
        ("state_topic", &cfg.state_topic),
        ("report_topic", &cfg.report_topic),
        ("availability_topic", &cfg.availability_topic),
        ("error_topic", &cfg.error_topic),
    ] {
        if let Some(t) = non_empty(topic) {
            if let Err(e) = validate_filter(t) {
                errors.push(FieldError::new(format!("config.{name}"), e));
            }
        }
    }
    let (min, max) = (cfg.min_temperature, cfg.max_temperature);
    if !(min.is_finite() && (5.0..=30.0).contains(&min)) {
        errors.push(FieldError::new("config.min_temperature", "entre 5 et 30 °C"));
    }
    if !(max.is_finite() && (15.0..=40.0).contains(&max)) {
        errors.push(FieldError::new("config.max_temperature", "entre 15 et 40 °C"));
    } else if min.is_finite() && max <= min {
        errors.push(FieldError::new(
            "config.max_temperature",
            "doit être supérieure à la consigne minimale",
        ));
    }
    if ![0.1, 0.5, 1.0].iter().any(|s| (cfg.temperature_step - s).abs() < 1e-9) {
        errors.push(FieldError::new("config.temperature_step", "0,1, 0,5 ou 1 °C"));
    }
    if !(5..=600).contains(&cfg.confirmation_timeout_seconds) {
        errors.push(FieldError::new(
            "config.confirmation_timeout_seconds",
            "entre 5 et 600 secondes",
        ));
    }
    if !(100..=60_000).contains(&cfg.min_command_interval_ms) {
        errors.push(FieldError::new(
            "config.min_command_interval_ms",
            "entre 100 et 60000 ms",
        ));
    }
    errors
}

/// Éléments de configuration manquants pour commander le climatiseur.
pub fn missing(cfg: &ClimateConfig) -> Vec<String> {
    if non_empty(&cfg.command_topic).is_none() {
        vec!["topic de commande".to_string()]
    } else {
        Vec::new()
    }
}

/// Le climatiseur rapporte-t-il son état (confirmation des commandes) ?
pub fn has_feedback(cfg: &ClimateConfig) -> bool {
    non_empty(&cfg.state_topic).is_some()
}

// ---------------------------------------------------------------------------
// État rapporté
// ---------------------------------------------------------------------------

/// État d'un climatiseur : chaque champ est absent tant qu'il n'a pas été
/// rapporté (toutes les unités ne gèrent pas toutes les fonctions).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClimateState {
    /// Module Faikin connecté au broker.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_online: Option<bool>,
    /// Liaison entre le module et le climatiseur établie.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub online: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ClimateMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan: Option<FanSpeed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swing_horizontal: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swing_vertical: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub econo: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub powerful: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comfort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streamer: Option<bool>,
    /// Température de la pièce mesurée par l'unité (ou par une sonde déportée).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_temperature: Option<f64>,
    /// Température de l'air aspiré par l'unité intérieure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inlet_temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_temperature: Option<f64>,
    /// Température du fluide frigorigène.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub liquid_temperature: Option<f64>,
    /// Fréquence du compresseur (Hz) : 0 à l'arrêt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compressor_frequency: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan_rpm: Option<f64>,
    /// En mode automatique : chauffe (sinon refroidit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heating: Option<bool>,
    /// Protection antigel ou dégivrage en cours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antifreeze: Option<bool>,
    /// Pilotage par l'automatisme interne du module ou une sonde externe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_control: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

macro_rules! merge_fields {
    ($dst:expr, $src:expr, $($field:ident),+ $(,)?) => {
        $(if $src.$field.is_some() { $dst.$field = $src.$field.clone(); })+
    };
}

impl ClimateState {
    /// Reporte les champs présents dans `patch`.
    pub fn merge(&mut self, patch: &ClimateState) {
        merge_fields!(
            self,
            patch,
            module_online,
            online,
            power,
            mode,
            target_temperature,
            fan,
            swing_horizontal,
            swing_vertical,
            econo,
            powerful,
            quiet,
            comfort,
            streamer,
            room_temperature,
            inlet_temperature,
            outside_temperature,
            liquid_temperature,
            compressor_frequency,
            fan_rpm,
            heating,
            antifreeze,
            external_control,
            model,
        );
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Température de la pièce : sonde de la pièce, à défaut air aspiré.
    pub fn indoor_temperature(&self) -> Option<f64> {
        self.room_temperature.or(self.inlet_temperature)
    }
}

/// Nombre d'un état (`21.5`) ou d'un relevé périodique (`[min, moyenne, max]`).
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Array(a) if a.len() == 3 => a[1].as_f64(),
        Value::Array(a) if a.len() == 2 => Some((a[0].as_f64()? + a[1].as_f64()?) / 2.0),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite())
}

/// Booléen d'un état, ou fraction du temps où il était vrai pendant la
/// période d'un relevé (inconnu s'il a changé pendant la période).
fn boolean(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_f64()? {
            x if x <= 0.0 => Some(false),
            x if x >= 1.0 => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn letter(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim)
}

/// Lit l'état complet (`state/<nom>/status`) ou le relevé périodique
/// (`Faikin/<nom>`) d'un module Faikin.
pub fn parse_status(payload: &[u8]) -> Result<ClimateState, String> {
    let json: Value = serde_json::from_slice(payload).map_err(|e| format!("JSON invalide : {e}"))?;
    let obj = json.as_object().ok_or("objet JSON attendu")?;
    let get = |key: &str| obj.get(key);
    let flag = |key: &str| get(key).and_then(boolean);
    // Le module rapporte `null` (ou une valeur ≥ 100) quand une sonde manque.
    let temperature = |key: &str| get(key).and_then(number).filter(|t| (-50.0..100.0).contains(t));
    let state = ClimateState {
        module_online: None,
        online: flag("online"),
        power: flag("power"),
        mode: get("mode").and_then(letter).and_then(ClimateMode::from_letter),
        target_temperature: temperature("temp"),
        fan: get("fan").and_then(letter).and_then(FanSpeed::from_letter),
        swing_horizontal: flag("swingh"),
        swing_vertical: flag("swingv"),
        econo: flag("econo"),
        powerful: flag("powerful"),
        quiet: flag("quiet"),
        comfort: flag("comfort"),
        streamer: flag("streamer"),
        room_temperature: temperature("home"),
        inlet_temperature: temperature("inlet"),
        outside_temperature: temperature("outside"),
        liquid_temperature: temperature("liquid"),
        compressor_frequency: get("comp").and_then(number).filter(|f| *f >= 0.0),
        fan_rpm: get("fanrpm").and_then(number).filter(|f| *f >= 0.0),
        heating: flag("heat"),
        antifreeze: flag("antifreeze"),
        external_control: flag("control"),
        model: get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(|m| m.chars().take(40).collect()),
    };
    if state.is_empty() {
        return Err("aucun réglage ni aucune mesure de climatiseur reconnu".into());
    }
    Ok(state)
}

/// Présence du module : `{"up": <secondes>}` en ligne, `{"up": false}` à la
/// déconnexion (dernière volonté retenue), ou un texte simple.
pub fn parse_availability(payload: &[u8]) -> Result<bool, String> {
    let text = std::str::from_utf8(payload)
        .map_err(|_| "payload non UTF-8".to_string())?
        .trim();
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(obj)) => match obj.get("up") {
            Some(Value::Bool(up)) => Ok(*up),
            Some(Value::Number(n)) => Ok(n.as_f64().is_some_and(|x| x > 0.0)),
            _ => Err("champ « up » absent".into()),
        },
        Ok(Value::Bool(up)) => Ok(up),
        _ => match text.to_ascii_lowercase().as_str() {
            "online" | "true" | "1" | "on" => Ok(true),
            "offline" | "false" | "0" | "off" => Ok(false),
            _ => Err(format!("présence « {text} » non reconnue")),
        },
    }
}

/// Réglage refusé (`{"field":"swingh","error":"Setting cannot be controlled"}`).
pub fn parse_error(payload: &[u8]) -> String {
    let raw = String::from_utf8_lossy(payload);
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return raw.trim().chars().take(200).collect();
    };
    let field = obj.get("field").and_then(Value::as_str).unwrap_or("?");
    let error = match obj.get("error").and_then(Value::as_str).unwrap_or("") {
        "Setting cannot be controlled" => "réglage non pris en charge par ce climatiseur",
        "Value is not a valid value" => "valeur non valide",
        "No value" => "valeur manquante",
        other => other,
    };
    format!("{field} : {error}").chars().take(200).collect()
}

// ---------------------------------------------------------------------------
// Commandes
// ---------------------------------------------------------------------------

/// Réglages demandés : seuls les champs présents sont envoyés.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ClimateSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ClimateMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan: Option<FanSpeed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swing_horizontal: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swing_vertical: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub econo: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub powerful: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comfort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streamer: Option<bool>,
}

/// Interrupteurs simples : (champ, nom Faikin, libellé).
type FlagField = (
    fn(&ClimateSettings) -> Option<bool>,
    fn(&ClimateState) -> Option<bool>,
    &'static str,
    &'static str,
);

const FLAGS: [FlagField; 8] = [
    (|s| s.power, |s| s.power, "power", ""),
    (
        |s| s.swing_horizontal,
        |s| s.swing_horizontal,
        "swingh",
        "balayage horizontal",
    ),
    (
        |s| s.swing_vertical,
        |s| s.swing_vertical,
        "swingv",
        "balayage vertical",
    ),
    (|s| s.econo, |s| s.econo, "econo", "mode éco"),
    (|s| s.powerful, |s| s.powerful, "powerful", "mode puissance"),
    (|s| s.quiet, |s| s.quiet, "quiet", "mode silencieux"),
    (|s| s.comfort, |s| s.comfort, "comfort", "flux d'air confort"),
    (|s| s.streamer, |s| s.streamer, "streamer", "purification de l'air"),
];

fn format_temperature(t: f64) -> String {
    let text = if (t.fract()).abs() < 1e-9 {
        format!("{t:.0}")
    } else {
        format!("{t:.1}")
    };
    format!("{} °C", text.replace('.', ","))
}

impl ClimateSettings {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Contrôle des réglages demandés ; la consigne est ramenée au pas configuré.
    pub fn normalized(mut self, cfg: &ClimateConfig) -> Result<Self, String> {
        if self.is_empty() {
            return Err("aucun réglage demandé".into());
        }
        if let Some(t) = self.target_temperature {
            if !t.is_finite() || t < cfg.min_temperature || t > cfg.max_temperature {
                return Err(format!(
                    "consigne attendue entre {} et {}",
                    format_temperature(cfg.min_temperature),
                    format_temperature(cfg.max_temperature)
                ));
            }
            let step = if cfg.temperature_step > 0.0 {
                cfg.temperature_step
            } else {
                0.5
            };
            let rounded = ((t / step).round() * step * 10.0).round() / 10.0;
            self.target_temperature = Some(rounded.clamp(cfg.min_temperature, cfg.max_temperature));
        }
        Ok(self)
    }

    /// Objet JSON attendu par Faikin sur son topic de commande.
    pub fn payload(&self) -> String {
        let mut obj = Map::new();
        for (get, _, name, _) in FLAGS {
            if let Some(v) = get(self) {
                obj.insert(name.into(), Value::Bool(v));
            }
        }
        if let Some(mode) = self.mode {
            obj.insert("mode".into(), json!(mode.letter()));
        }
        if let Some(t) = self.target_temperature {
            obj.insert("temp".into(), json!(t));
        }
        if let Some(fan) = self.fan {
            obj.insert("fan".into(), json!(fan.letter()));
        }
        Value::Object(obj).to_string()
    }

    /// L'état rapporté correspond-il à tous les réglages demandés ?
    pub fn satisfied_by(&self, state: &ClimateState) -> bool {
        let flags = FLAGS
            .iter()
            .all(|(wanted, reported, _, _)| wanted(self).is_none_or(|w| reported(state) == Some(w)));
        flags
            && self.mode.is_none_or(|m| state.mode == Some(m))
            && self.fan.is_none_or(|f| state.fan == Some(f))
            && self.target_temperature.is_none_or(|t| {
                state
                    .target_temperature
                    .is_some_and(|r| (r - t).abs() <= TARGET_TOLERANCE + 1e-9)
            })
    }

    /// Résumé lisible (« marche, chauffage, consigne 21,5 °C »).
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(power) = self.power {
            parts.push(if power { "marche" } else { "arrêt" }.to_string());
        }
        if let Some(mode) = self.mode {
            parts.push(mode.label().to_string());
        }
        if let Some(t) = self.target_temperature {
            parts.push(format!("consigne {}", format_temperature(t)));
        }
        if let Some(fan) = self.fan {
            parts.push(format!("ventilation {}", fan.label()));
        }
        for (get, _, _, label) in FLAGS.iter().skip(1) {
            if let Some(v) = get(self) {
                parts.push(format!("{label} {}", if v { "activé" } else { "désactivé" }));
            }
        }
        if parts.is_empty() {
            "aucun réglage".into()
        } else {
            parts.join(", ")
        }
    }
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Unit {
    id: Uuid,
    name: String,
    enabled: bool,
    config: ClimateConfig,
}

/// Rôle d'un topic suivi pour un climatiseur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feed {
    Status,
    Report,
    Availability,
    Error,
}

impl Unit {
    fn feeds(&self) -> [(Feed, Option<&str>); 4] {
        [
            (Feed::Status, non_empty(&self.config.state_topic)),
            (Feed::Report, non_empty(&self.config.report_topic)),
            (Feed::Availability, non_empty(&self.config.availability_topic)),
            (Feed::Error, non_empty(&self.config.error_topic)),
        ]
    }

    fn feed_of(&self, topic: &str) -> Option<Feed> {
        self.feeds()
            .into_iter()
            .find_map(|(feed, filter)| filter.filter(|f| topic_matches(f, topic)).map(|_| feed))
    }

    fn command_topic(&self) -> Option<&str> {
        non_empty(&self.config.command_topic)
    }
}

/// Dernier état connu d'un climatiseur.
#[derive(Debug, Clone, Serialize)]
pub struct ClimateStateView {
    pub device_id: Uuid,
    pub state: ClimateState,
    /// Dernier message reçu du module.
    pub reported_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
struct Pending {
    id: Uuid,
    settings: ClimateSettings,
    deadline: DateTime<Utc>,
}

pub struct ClimateService {
    publisher: Arc<dyn CommandPublisher>,
    units: RwLock<Vec<Unit>>,
    states: RwLock<HashMap<Uuid, ClimateStateView>>,
    pending: Mutex<HashMap<Uuid, Pending>>,
    last_command: Mutex<HashMap<Uuid, Instant>>,
    /// Dernière mesure enregistrée par équipement et type : (instant, valeur).
    recorded: Mutex<HashMap<RecordKey, (DateTime<Utc>, f64)>>,
}

type StateRow = (Uuid, Option<Value>, DateTime<Utc>);

/// Équipement et type de mesure.
type RecordKey = (Uuid, &'static str);

impl ClimateService {
    pub fn new(publisher: Arc<dyn CommandPublisher>) -> Self {
        Self {
            publisher,
            units: RwLock::new(Vec::new()),
            states: RwLock::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            last_command: Mutex::new(HashMap::new()),
            recorded: Mutex::new(HashMap::new()),
        }
    }

    pub async fn reload(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        let units: Vec<Unit> = list_devices(db, None, Some(KIND))
            .await?
            .into_iter()
            .map(|d| Unit {
                id: d.id,
                name: d.name,
                enabled: d.enabled,
                config: serde_json::from_value(d.config).unwrap_or_default(),
            })
            .collect();
        let ids: Vec<Uuid> = units.iter().map(|u| u.id).collect();
        *self.units.write().expect("verrou climatiseurs") = units;
        let rows: Vec<StateRow> = sqlx::query_as(
            "SELECT device_id, details, reported_at FROM device_states WHERE device_id = ANY($1) AND details IS NOT NULL",
        )
        .bind(&ids)
        .fetch_all(db)
        .await?;
        let mut states = self.states.write().expect("verrou états climatiseurs");
        states.retain(|id, _| ids.contains(id));
        for (device_id, details, reported_at) in rows {
            let Some(state) = details.and_then(|d| serde_json::from_value::<ClimateState>(d).ok()) else {
                continue;
            };
            // L'état en mémoire, plus récent, prime sur la base.
            states.entry(device_id).or_insert(ClimateStateView {
                device_id,
                state,
                reported_at,
            });
        }
        Ok(())
    }

    /// Topics à souscrire (climatiseurs activés).
    pub fn subscription_topics(&self) -> Vec<String> {
        self.units
            .read()
            .expect("verrou climatiseurs")
            .iter()
            .filter(|u| u.enabled)
            .flat_map(|u| u.feeds().into_iter().filter_map(|(_, t)| t.map(str::to_string)))
            .collect()
    }

    /// Un climatiseur, même désactivé, utilise-t-il ce topic ?
    pub fn uses_topic(&self, topic: &str) -> bool {
        self.units.read().expect("verrou climatiseurs").iter().any(|u| {
            u.command_topic()
                .is_some_and(|c| topic == c || topic.strip_prefix(c).is_some_and(|rest| rest.starts_with('/')))
                || u.feed_of(topic).is_some()
        })
    }

    pub fn state_of(&self, device_id: Uuid) -> Option<ClimateStateView> {
        self.states
            .read()
            .expect("verrou états climatiseurs")
            .get(&device_id)
            .cloned()
    }

    pub fn pending_command(&self, device_id: Uuid) -> Option<Uuid> {
        self.pending
            .lock()
            .expect("verrou commandes climatiseurs")
            .get(&device_id)
            .map(|p| p.id)
    }

    /// Envoie des réglages à un climatiseur, puis demande son état pour
    /// obtenir la confirmation.
    pub async fn send(
        &self,
        app: &AppState,
        device_id: Uuid,
        settings: ClimateSettings,
        source: &str,
    ) -> AppResult<CommandRecord> {
        if !app.settings.get().security.device_commands_enabled {
            return Err(AppError::Forbidden(
                "l'envoi de commandes aux équipements est désactivé (Configuration > Sécurité)".into(),
            ));
        }
        let unit = self
            .units
            .read()
            .expect("verrou climatiseurs")
            .iter()
            .find(|u| u.id == device_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("climatiseur"))?;
        if !unit.enabled {
            return Err(AppError::Conflict("équipement désactivé".into()));
        }
        let topic = unit
            .command_topic()
            .ok_or_else(|| AppError::Conflict("topic de commande non configuré pour ce climatiseur".into()))?
            .to_string();
        let settings = settings
            .normalized(&unit.config)
            .map_err(|e| AppError::field("settings", e))?;
        {
            let pending = self.pending.lock().expect("verrou commandes climatiseurs");
            if pending
                .get(&device_id)
                .is_some_and(|p| p.deadline > Utc::now() && p.settings == settings)
            {
                return Err(AppError::TooManyRequests(
                    "une commande identique attend déjà sa confirmation".into(),
                ));
            }
        }
        {
            let mut last = self.last_command.lock().expect("verrou commandes climatiseurs");
            let min_interval = Duration::from_millis(unit.config.min_command_interval_ms);
            if last.get(&device_id).is_some_and(|t| t.elapsed() < min_interval) {
                return Err(AppError::TooManyRequests(
                    "commande trop rapprochée de la précédente".into(),
                ));
            }
            last.insert(device_id, Instant::now());
        }

        let id = Uuid::new_v4();
        let details = serde_json::to_value(&settings).map_err(anyhow::Error::from)?;
        sqlx::query(
            "INSERT INTO device_commands (id, device_id, command, value, status, source, details)
             VALUES ($1, $2, $3, $4, 'pending', $5, $6)",
        )
        .bind(id)
        .bind(device_id)
        .bind(COMMAND)
        .bind(settings.target_temperature)
        .bind(source)
        .bind(&details)
        .execute(&app.db)
        .await?;

        let result = self
            .publisher
            .publish(&topic, settings.payload().into_bytes(), 1, false)
            .await;
        if result.is_ok() {
            // Le module publie alors son état complet, une fois le réglage appliqué.
            let status_topic = format!("{topic}/status");
            if let Err(e) = self.publisher.publish(&status_topic, Vec::new(), 1, false).await {
                tracing::warn!(topic = %status_topic, erreur = %e, "demande d'état du climatiseur non envoyée");
            }
        }
        let feedback = has_feedback(&unit.config);
        let (status, error) = match &result {
            Ok(()) if feedback => ("sent", None),
            Ok(()) => ("unconfirmable", None),
            Err(e) => ("failed", Some(e.clone())),
        };
        let record: CommandRecord = sqlx::query_as(&format!(
            "UPDATE device_commands SET status = $2, error = $3, sent_at = CASE WHEN $2 = 'failed' THEN NULL ELSE now() END
             WHERE id = $1 RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(id)
        .bind(status)
        .bind(&error)
        .fetch_one(&app.db)
        .await?;

        if status == "sent" {
            let deadline = Utc::now() + chrono::Duration::seconds(unit.config.confirmation_timeout_seconds.into());
            self.pending.lock().expect("verrou commandes climatiseurs").insert(
                device_id,
                Pending {
                    id,
                    settings: settings.clone(),
                    deadline,
                },
            );
        }
        let summary = settings.describe();
        let message = match status {
            "failed" => format!(
                "Échec de la commande « {summary} » pour {} : {}",
                unit.name,
                error.clone().unwrap_or_default()
            ),
            "unconfirmable" => format!(
                "Commande « {summary} » transmise à {} (aucun retour d'état configuré : exécution non confirmée)",
                unit.name
            ),
            _ => format!(
                "Commande « {summary} » transmise à {}, en attente de confirmation",
                unit.name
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
            .details(json!({ "command": COMMAND, "settings": details, "status": status })),
        );
        app.hub.publish("device_command", &record);
        if let Err(e) = result {
            return Err(AppError::Unavailable(format!("commande non transmise : {e}")));
        }
        Ok(record)
    }

    /// Traite un message d'un climatiseur (état, relevé, présence, refus).
    pub async fn handle_message(&self, app: &AppState, msg: &InboundMessage) -> Vec<BindingResult> {
        let matching: Vec<(Unit, Feed)> = self
            .units
            .read()
            .expect("verrou climatiseurs")
            .iter()
            .filter(|u| u.enabled)
            .filter_map(|u| u.feed_of(&msg.topic).map(|f| (u.clone(), f)))
            .collect();
        let mut results = Vec::new();
        for (unit, feed) in matching {
            let outcome: Result<String, String> = match feed {
                Feed::Status | Feed::Report => match parse_status(&msg.payload) {
                    Ok(patch) => {
                        let text = describe_patch(&patch);
                        self.apply(app, &unit, &patch, msg.received_at, !msg.retained).await;
                        Ok(text)
                    }
                    Err(e) => Err(e),
                },
                Feed::Availability => match parse_availability(&msg.payload) {
                    Ok(up) => {
                        let patch = ClimateState {
                            module_online: Some(up),
                            ..ClimateState::default()
                        };
                        self.apply(app, &unit, &patch, msg.received_at, false).await;
                        Ok(format!("module {}", if up { "en ligne" } else { "hors ligne" }))
                    }
                    Err(e) => Err(e),
                },
                Feed::Error => {
                    let error = parse_error(&msg.payload);
                    if !msg.retained {
                        self.reject_pending(app, &unit, &error).await;
                    }
                    Ok(format!("réglage refusé : {error}"))
                }
            };
            let (status, message) = match outcome {
                Ok(text) => (BindingResultStatus::Ok, text),
                Err(e) => (BindingResultStatus::Error, e),
            };
            results.push(BindingResult {
                binding_id: unit.id,
                device_id: unit.id,
                device_name: unit.name.clone(),
                status,
                values: Vec::new(),
                message: Some(message),
                timestamp_source: None,
            });
        }
        results
    }

    async fn apply(&self, app: &AppState, unit: &Unit, patch: &ClimateState, at: DateTime<Utc>, fresh: bool) {
        let (view, previous) = {
            let mut states = self.states.write().expect("verrou états climatiseurs");
            let previous = states.get(&unit.id).map(|v| v.state.clone());
            let mut state = previous.clone().unwrap_or_default();
            state.merge(patch);
            let view = ClimateStateView {
                device_id: unit.id,
                state,
                reported_at: at,
            };
            states.insert(unit.id, view.clone());
            (view, previous)
        };
        let power_text = view.state.power.map(|on| if on { "on" } else { "off" });
        let details = serde_json::to_value(&view.state).unwrap_or(Value::Null);
        if let Err(e) = sqlx::query(
            "INSERT INTO device_states (device_id, state, position, reported_at, details) VALUES ($1, $2, NULL, $3, $4)
             ON CONFLICT (device_id) DO UPDATE SET state = EXCLUDED.state, position = NULL,
                reported_at = EXCLUDED.reported_at, details = EXCLUDED.details",
        )
        .bind(unit.id)
        .bind(power_text)
        .bind(at)
        .bind(&details)
        .execute(&app.db)
        .await
        {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "état de climatiseur non enregistré");
        }
        app.hub.publish("climate_state", &view);
        self.log_transitions(app, unit, previous.as_ref(), &view.state);
        if fresh && unit.config.record_measurements {
            self.record_measurements(app, unit.id, patch, &view.state, at);
        }
        self.confirm_pending(app, unit, &view.state).await;
    }

    /// Journalise les changements d'état, quelle qu'en soit l'origine
    /// (tableau de bord, télécommande, programmation du climatiseur).
    fn log_transitions(&self, app: &AppState, unit: &Unit, previous: Option<&ClimateState>, state: &ClimateState) {
        let Some(previous) = previous else {
            return;
        };
        let emit = |severity: Severity, message: String| {
            app.events
                .emit(NewEvent::new(Category::Device, severity, "device", message).device(unit.id));
        };
        if let (Some(was), Some(now)) = (previous.power, state.power) {
            if was != now {
                let message = if now {
                    let mut detail: Vec<String> = Vec::new();
                    if let Some(mode) = state.mode {
                        detail.push(mode.label().into());
                    }
                    if let Some(t) = state.target_temperature {
                        detail.push(format!("consigne {}", format_temperature(t)));
                    }
                    if detail.is_empty() {
                        format!("« {} » allumé", unit.name)
                    } else {
                        format!("« {} » allumé ({})", unit.name, detail.join(", "))
                    }
                } else {
                    format!("« {} » éteint", unit.name)
                };
                emit(Severity::Info, message);
            }
        }
        if let (Some(was), Some(now)) = (previous.module_online, state.module_online) {
            if was != now {
                if now {
                    emit(
                        Severity::Info,
                        format!("« {} » : module Faikin de nouveau en ligne", unit.name),
                    );
                } else {
                    emit(
                        Severity::Warning,
                        format!("« {} » : module Faikin hors ligne", unit.name),
                    );
                }
            }
        }
        if let (Some(was), Some(now)) = (previous.online, state.online) {
            if was != now {
                if now {
                    emit(
                        Severity::Info,
                        format!("« {} » : liaison avec le climatiseur rétablie", unit.name),
                    );
                } else {
                    emit(
                        Severity::Warning,
                        format!("« {} » : le module ne communique plus avec le climatiseur", unit.name),
                    );
                }
            }
        }
    }

    /// Températures, consigne (climatiseur allumé) et fréquence du compresseur.
    fn record_measurements(
        &self,
        app: &AppState,
        device_id: Uuid,
        patch: &ClimateState,
        state: &ClimateState,
        at: DateTime<Utc>,
    ) {
        let candidates: [(&'static str, Option<f64>, &str); 4] = [
            ("temperature", patch.indoor_temperature(), "°C"),
            ("outdoor_temperature", patch.outside_temperature, "°C"),
            (
                "target_temperature",
                patch.target_temperature.filter(|_| state.power == Some(true)),
                "°C",
            ),
            ("compressor_frequency", patch.compressor_frequency, "Hz"),
        ];
        for (kind, value, unit) in candidates {
            let Some(value) = value else {
                continue;
            };
            if !self.should_record(device_id, kind, value, at) {
                continue;
            }
            app.persister.enqueue(MeasurementRow {
                device_id,
                kind: kind.to_string(),
                ts: at,
                value,
                unit: unit.to_string(),
                binding_id: None,
                received_at: at,
            });
        }
    }

    /// Une mesure par minute au plus ; un changement de consigne est noté tout de suite.
    fn should_record(&self, device_id: Uuid, kind: &'static str, value: f64, at: DateTime<Utc>) -> bool {
        let mut recorded = self.recorded.lock().expect("verrou mesures climatiseurs");
        let due = recorded.get(&(device_id, kind)).is_none_or(|(ts, last)| {
            let elapsed = at - *ts;
            elapsed >= chrono::Duration::seconds(RECORD_INTERVAL_SECONDS)
                || (kind == "target_temperature"
                    && (last - value).abs() > 0.01
                    && elapsed >= chrono::Duration::seconds(1))
        });
        if due {
            recorded.insert((device_id, kind), (at, value));
        }
        due
    }

    async fn confirm_pending(&self, app: &AppState, unit: &Unit, state: &ClimateState) {
        let confirmed = {
            let mut pending = self.pending.lock().expect("verrou commandes climatiseurs");
            match pending.get(&unit.id) {
                Some(p) if p.settings.satisfied_by(state) => pending.remove(&unit.id),
                _ => None,
            }
        };
        let Some(p) = confirmed else {
            return;
        };
        let updated: Result<Option<CommandRecord>, _> = sqlx::query_as(&format!(
            "UPDATE device_commands SET status = 'confirmed', confirmed_at = now() WHERE id = $1 AND status = 'sent'
             RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(p.id)
        .fetch_optional(&app.db)
        .await;
        if let Ok(Some(record)) = updated {
            app.events.emit(
                NewEvent::new(
                    Category::Device,
                    Severity::Info,
                    "device",
                    format!("Commande « {} » confirmée par {}", p.settings.describe(), unit.name),
                )
                .device(unit.id),
            );
            app.hub.publish("device_command", &record);
        }
    }

    /// Réglage refusé par le module : la commande en attente échoue.
    async fn reject_pending(&self, app: &AppState, unit: &Unit, error: &str) {
        let pending = self
            .pending
            .lock()
            .expect("verrou commandes climatiseurs")
            .remove(&unit.id);
        let message = match &pending {
            Some(p) => format!(
                "Commande « {} » refusée par {} : {error}",
                p.settings.describe(),
                unit.name
            ),
            None => format!("Réglage refusé par {} : {error}", unit.name),
        };
        app.events
            .emit(NewEvent::new(Category::Device, Severity::Warning, "device", message).device(unit.id));
        let Some(p) = pending else {
            return;
        };
        let updated: Result<Option<CommandRecord>, _> = sqlx::query_as(&format!(
            "UPDATE device_commands SET status = 'failed', error = $2 WHERE id = $1 AND status = 'sent'
             RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(p.id)
        .bind(format!("refusée par le module : {error}"))
        .fetch_optional(&app.db)
        .await;
        if let Ok(Some(record)) = updated {
            app.hub.publish("device_command", &record);
        }
    }

    /// Passe en « timeout » les commandes non confirmées dans le délai.
    pub async fn check_timeouts(&self, app: &AppState) {
        let now = Utc::now();
        let expired: Vec<(Uuid, Pending)> = {
            let mut pending = self.pending.lock().expect("verrou commandes climatiseurs");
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
                    .units
                    .read()
                    .expect("verrou climatiseurs")
                    .iter()
                    .find(|u| u.id == device_id)
                    .map(|u| u.name.clone())
                    .unwrap_or_default();
                app.events.emit(
                    NewEvent::new(
                        Category::Device,
                        Severity::Warning,
                        "device",
                        format!(
                            "Aucune confirmation reçue pour la commande « {} » de {name}",
                            p.settings.describe()
                        ),
                    )
                    .device(device_id),
                );
                app.hub.publish("device_command", &record);
            }
        }
    }
}

/// Résumé d'un message pour l'explorateur MQTT.
fn describe_patch(patch: &ClimateState) -> String {
    let mut parts = Vec::new();
    if let Some(power) = patch.power {
        parts.push(if power { "allumé" } else { "éteint" }.to_string());
    }
    if let Some(mode) = patch.mode {
        parts.push(mode.label().to_string());
    }
    if let Some(t) = patch.target_temperature {
        parts.push(format!("consigne {}", format_temperature(t)));
    }
    if let Some(t) = patch.indoor_temperature() {
        parts.push(format!("pièce {}", format_temperature(t)));
    }
    if let Some(t) = patch.outside_temperature {
        parts.push(format!("extérieur {}", format_temperature(t)));
    }
    if parts.is_empty() {
        "état du climatiseur".into()
    } else {
        format!("climatiseur : {}", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faikin_topics_follow_the_hostname() {
        let cfg = faikin_config("GuestAC");
        assert_eq!(cfg.command_topic.as_deref(), Some("command/GuestAC"));
        assert_eq!(cfg.state_topic.as_deref(), Some("state/GuestAC/status"));
        assert_eq!(cfg.report_topic.as_deref(), Some("Faikin/GuestAC"));
        assert_eq!(cfg.availability_topic.as_deref(), Some("state/GuestAC"));
        assert_eq!(cfg.error_topic.as_deref(), Some("error/GuestAC/control"));
        assert!(validate(&cfg).is_empty());
        assert!(missing(&cfg).is_empty());
        assert!(has_feedback(&cfg));
        assert_eq!(missing(&ClimateConfig::default()), vec!["topic de commande"]);
    }

    #[test]
    fn config_validation() {
        let bad = ClimateConfig {
            command_topic: Some("command/+".into()),
            state_topic: Some("state/#/x".into()),
            min_temperature: 25.0,
            max_temperature: 20.0,
            temperature_step: 0.3,
            confirmation_timeout_seconds: 1,
            min_command_interval_ms: 10,
            ..ClimateConfig::default()
        };
        let fields: Vec<String> = validate(&bad).into_iter().map(|e| e.field).collect();
        for f in [
            "config.command_topic",
            "config.state_topic",
            "config.max_temperature",
            "config.temperature_step",
            "config.confirmation_timeout_seconds",
            "config.min_command_interval_ms",
        ] {
            assert!(fields.iter().any(|x| x == f), "{f} absent de {fields:?}");
        }
    }

    #[test]
    fn reads_the_full_status() {
        let payload = br#"{"online":true,"control":false,"model":"FTXM25R","home":21.5,"heat":true,
            "slave":false,"antifreeze":false,"flap":false,"fanrpm":820,"comp":34,"outside":4.0,"inlet":22.0,
            "liquid":null,"power":true,"mode":"H","temp":21.0,"fan":"A","swingh":false,"swingv":true,
            "econo":false,"powerful":false,"comfort":false,"streamer":false,"sensor":false,"quiet":false,
            "autor":0.0,"autot":0.0,"auto0":"00:00","auto1":"00:00","autop":false}"#;
        let s = parse_status(payload).unwrap();
        assert_eq!(s.power, Some(true));
        assert_eq!(s.mode, Some(ClimateMode::Heat));
        assert_eq!(s.target_temperature, Some(21.0));
        assert_eq!(s.fan, Some(FanSpeed::Auto));
        assert_eq!(s.swing_vertical, Some(true));
        assert_eq!(s.room_temperature, Some(21.5));
        assert_eq!(s.outside_temperature, Some(4.0));
        assert_eq!(s.liquid_temperature, None);
        assert_eq!(s.compressor_frequency, Some(34.0));
        assert_eq!(s.model.as_deref(), Some("FTXM25R"));
        assert_eq!(s.online, Some(true));
        assert_eq!(s.module_online, None);
    }

    #[test]
    fn reads_the_periodic_report_with_statistics() {
        // Valeurs ayant varié pendant la minute : [min, moyenne, max] ; booléen
        // vrai la moitié du temps : inconnu.
        let payload = br#"{"ts":"2026-12-05T20:00:00Z","online":true,"home":[21.0,21.25,21.5],
            "outside":3.5,"comp":[30,32,36],"power":0.5,"mode":"C","temp":24.0,"fan":"Q"}"#;
        let s = parse_status(payload).unwrap();
        assert_eq!(s.room_temperature, Some(21.25));
        assert_eq!(s.outside_temperature, Some(3.5));
        assert_eq!(s.compressor_frequency, Some(32.0));
        assert_eq!(s.power, None);
        assert_eq!(s.mode, Some(ClimateMode::Cool));
        assert_eq!(s.fan, Some(FanSpeed::Quiet));
        assert!(parse_status(br#"{"ts":"2026-12-05T20:00:00Z"}"#).is_err());
        assert!(parse_status(b"pas du json").is_err());
        // Mode inconnu du tableau de bord (« 4 ») et sonde absente (≥ 100) ignorés.
        let odd = parse_status(br#"{"mode":"4","home":150.0,"power":false}"#).unwrap();
        assert_eq!((odd.mode, odd.room_temperature, odd.power), (None, None, Some(false)));
    }

    #[test]
    fn reads_module_presence_and_refusals() {
        assert_eq!(
            parse_availability(br#"{"id":"30AEA4","up":1234,"mqtt-up":1}"#),
            Ok(true)
        );
        assert_eq!(parse_availability(br#"{"up":false}"#), Ok(false));
        assert_eq!(parse_availability(b"offline"), Ok(false));
        assert!(parse_availability(br#"{"id":"x"}"#).is_err());
        assert_eq!(
            parse_error(br#"{"field":"swingh","error":"Setting cannot be controlled"}"#),
            "swingh : réglage non pris en charge par ce climatiseur"
        );
    }

    #[test]
    fn merging_keeps_values_missing_from_a_message() {
        let mut state = parse_status(br#"{"power":true,"mode":"H","temp":21.0,"home":20.0}"#).unwrap();
        state.merge(&parse_status(br#"{"home":20.5,"outside":2.0}"#).unwrap());
        assert_eq!(state.power, Some(true));
        assert_eq!(state.target_temperature, Some(21.0));
        assert_eq!(state.room_temperature, Some(20.5));
        assert_eq!(state.outside_temperature, Some(2.0));
        let inlet_only = parse_status(br#"{"inlet":19.0}"#).unwrap();
        assert_eq!(inlet_only.indoor_temperature(), Some(19.0));
    }

    #[test]
    fn builds_faikin_commands() {
        let cfg = ClimateConfig::default();
        let settings = ClimateSettings {
            power: Some(true),
            mode: Some(ClimateMode::Heat),
            target_temperature: Some(21.3),
            fan: Some(FanSpeed::Speed3),
            swing_vertical: Some(false),
            ..ClimateSettings::default()
        }
        .normalized(&cfg)
        .unwrap();
        assert_eq!(settings.target_temperature, Some(21.5));
        let payload: Value = serde_json::from_str(&settings.payload()).unwrap();
        assert_eq!(
            payload,
            json!({"power": true, "mode": "H", "temp": 21.5, "fan": "3", "swingv": false})
        );
        assert_eq!(
            settings.describe(),
            "marche, chauffage, consigne 21,5 °C, ventilation 3, balayage vertical désactivé"
        );
        assert!(ClimateSettings::default().normalized(&cfg).is_err());
        let too_hot = ClimateSettings {
            target_temperature: Some(40.0),
            ..ClimateSettings::default()
        };
        assert!(too_hot.normalized(&cfg).is_err());
        // Champs inconnus refusés : une faute de frappe ne passe pas inaperçue.
        assert!(serde_json::from_value::<ClimateSettings>(json!({"powr": true})).is_err());
        assert_eq!(
            serde_json::from_value::<ClimateSettings>(json!({"fan": "quiet", "mode": "dry"})).unwrap(),
            ClimateSettings {
                fan: Some(FanSpeed::Quiet),
                mode: Some(ClimateMode::Dry),
                ..ClimateSettings::default()
            }
        );
    }

    #[test]
    fn confirmation_compares_only_the_requested_settings() {
        let settings = ClimateSettings {
            power: Some(true),
            target_temperature: Some(22.0),
            ..ClimateSettings::default()
        };
        let state = |json: &[u8]| parse_status(json).unwrap();
        assert!(!settings.satisfied_by(&state(br#"{"power":false,"temp":22.0}"#)));
        assert!(!settings.satisfied_by(&state(br#"{"power":true,"temp":20.0}"#)));
        assert!(!settings.satisfied_by(&state(br#"{"power":true}"#)));
        assert!(settings.satisfied_by(&state(br#"{"power":true,"temp":22.0,"mode":"C","fan":"5"}"#)));
        // Arrondi du module au degré (liaison CN_WIRED).
        let half = ClimateSettings {
            target_temperature: Some(21.5),
            ..ClimateSettings::default()
        };
        assert!(half.satisfied_by(&state(br#"{"temp":22.0}"#)));
    }
}
