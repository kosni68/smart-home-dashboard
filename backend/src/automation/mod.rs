//! Moteur d'automatisation modulaire.
//!
//! Une règle = un déclencheur, des conditions (toutes requises) et une suite
//! d'actions, éventuellement ramifiée par des « Si / Sinon ». Protections :
//! - validation complète avant activation ;
//! - déclenchement sur front (une mesure qui reste sous le seuil ne relance
//!   pas la règle) ;
//! - intervalle minimal par règle et plafond global d'exécutions par minute ;
//! - une règle ne s'exécute jamais en parallèle d'elle-même ;
//! - les alertes ne déclenchent pas de règles en cascade (pas de boucle) ;
//! - arrêt d'urgence : aucune commande physique n'est émise.

use std::{
    collections::{HashMap, HashSet},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    alerts::{ALERT_KINDS, AlertRecord, Notification, NotificationKind, dispatch},
    cameras::{
        detection::{self, CameraActivity, CameraEvent},
        onvif::Detection,
        recording::{self, MIN_RECORDING_SECONDS},
    },
    devices::{
        DeviceCommand,
        climate::{self, ClimateSettings},
        gate::{self, GateCommand},
        shutter::{ShutterCapabilities, ShutterCommand},
    },
    error::{AppError, AppResult, FieldError, Validator},
    events::{Category, NewEvent, Severity},
    house::{self, HouseMode},
    location::{self, Point, Tracker},
    pollen::POLLEN_VARIABLES,
    sensors::{Freshness, compute_freshness, kinds::validate_kind_name},
    settings::{MAX_RECORDING_SECONDS, WeatherSettings},
    state::AppState,
    sun::{self, SunEvent},
};

mod validation;
pub use validation::*;
mod store;
pub use store::*;
mod eval;
pub use eval::*;
mod engine;
pub use engine::*;
mod zone;
pub use zone::*;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CompareOp {
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
}

impl CompareOp {
    pub fn eval(self, left: f64, right: f64) -> bool {
        match self {
            Self::Lt => left < right,
            Self::Le => left <= right,
            Self::Gt => left > right,
            Self::Ge => left >= right,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    Measurement {
        device_id: Uuid,
        kind: String,
        op: CompareOp,
        value: f64,
    },
    /// Heure locale « HH:MM » ; `days` : 1 = lundi … 7 = dimanche (vide = tous).
    Schedule {
        at: String,
        #[serde(default)]
        days: Vec<u8>,
    },
    Interval {
        minutes: u32,
    },
    /// Lever ou coucher du soleil à la position de la maison, décalé de
    /// `offset_minutes` (négatif : avant) ; `days` comme pour `Schedule`.
    Sun {
        event: SunEvent,
        #[serde(default)]
        offset_minutes: i32,
        #[serde(default)]
        days: Vec<u8>,
    },
    Alert {
        #[serde(default)]
        kind: Option<String>,
    },
    /// Événement d'une caméra (toutes les caméras si `camera_id` est absent).
    Camera {
        #[serde(default)]
        camera_id: Option<Uuid>,
        event: CameraEvent,
    },
    /// Changement du mode de la maison (vers `mode`, ou n'importe lequel).
    HouseMode {
        #[serde(default)]
        mode: Option<HouseMode>,
    },
    /// Arrivée d'un téléphone suivi dans une zone, ou départ (n'importe quel
    /// téléphone si `tracker_id` est absent). Zone : cercle de `radius_meters`
    /// autour de `center`, ou de la maison s'il est absent.
    Zone {
        #[serde(default)]
        tracker_id: Option<Uuid>,
        event: ZoneEvent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<GeoPoint>,
        radius_meters: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Condition {
    Measurement {
        device_id: Uuid,
        kind: String,
        op: CompareOp,
        value: f64,
    },
    TimeBetween {
        start: String,
        end: String,
    },
    /// Il fait jour (entre le lever et le coucher du soleil) ou nuit.
    Daylight {
        daylight: bool,
    },
    Weather {
        field: String,
        op: CompareOp,
        value: f64,
    },
    SensorFresh {
        device_id: Uuid,
    },
    /// Activité détectée par une caméra dans les dernières minutes (ou son
    /// absence si `detected` est faux).
    CameraActivity {
        camera_id: Uuid,
        #[serde(default = "default_detection")]
        detection: Detection,
        within_minutes: u32,
        #[serde(default = "default_true")]
        detected: bool,
    },
    /// Mode de la maison parmi `modes`.
    HouseMode {
        modes: Vec<HouseMode>,
    },
    /// Téléphone dans la zone (dehors si `inside` est faux) d'après sa
    /// dernière position ; sans `tracker_id`, au moins un téléphone (ou aucun).
    Zone {
        #[serde(default)]
        tracker_id: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<GeoPoint>,
        radius_meters: u32,
        #[serde(default = "default_true")]
        inside: bool,
    },
}

fn default_detection() -> Detection {
    Detection::Motion
}

fn default_true() -> bool {
    true
}

fn default_notify_severity() -> Severity {
    Severity::Warning
}

/// Caméra photographiée : celle du déclencheur ou une caméra désignée.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum PhotoSource {
    Trigger,
    Camera { camera_id: Uuid },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Notify {
        #[serde(default = "default_notify_severity")]
        severity: Severity,
        message: String,
        /// Photo instantanée jointe (notifications push ntfy et Telegram).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        photo: Option<PhotoSource>,
    },
    LogEvent {
        message: String,
    },
    /// Commande d'un volet ou d'une prise (bloquée par l'arrêt d'urgence).
    DeviceCommand {
        device_id: Uuid,
        command: DeviceCommand,
        #[serde(default)]
        value: Option<f64>,
    },
    /// Réglages d'un climatiseur (bloqués par l'arrêt d'urgence).
    ClimateControl {
        device_id: Uuid,
        settings: ClimateSettings,
    },
    Delay {
        seconds: u32,
    },
    /// Enregistrement vidéo (durée par défaut des paramètres caméras si absente).
    RecordCamera {
        camera_id: Uuid,
        #[serde(default)]
        seconds: Option<u32>,
    },
    SetHouseMode {
        mode: HouseMode,
    },
    /// Branche : `then` si toutes les conditions sont remplies au moment où
    /// l'action est atteinte, `else` sinon ; la suite reprend ensuite.
    If {
        conditions: Vec<Condition>,
        #[serde(default)]
        then: Vec<Action>,
        #[serde(default, rename = "else")]
        otherwise: Vec<Action>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Definition {
    pub trigger: Trigger,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
}

/// Données météo utilisables en condition, en plus des pollens ([`POLLEN_VARIABLES`]).
pub const WEATHER_FIELDS: [&str; 6] = [
    "temperature",
    "apparent_temperature",
    "humidity",
    "wind_speed",
    "wind_gusts",
    "precipitation",
];

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RuleRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub definition: Value,
    pub min_interval_seconds: i32,
    pub last_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    pub definition: Definition,
    #[serde(default = "default_interval")]
    pub min_interval_seconds: i32,
}

fn default_interval() -> i32 {
    300
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RunRow {
    pub id: i64,
    pub rule_id: Uuid,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub status: String,
    pub trigger_info: Option<Value>,
    pub result: Option<Value>,
    pub error: Option<String>,
}
