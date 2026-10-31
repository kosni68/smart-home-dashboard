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
        gate::{self, GateCommand},
        shutter::{ShutterCapabilities, ShutterCommand},
    },
    error::{AppError, AppResult, FieldError, Validator},
    events::{Category, NewEvent, Severity},
    house::{self, HouseMode},
    pollen::POLLEN_VARIABLES,
    sensors::{Freshness, compute_freshness, kinds::validate_kind_name},
    settings::{MAX_RECORDING_SECONDS, WeatherSettings},
    state::AppState,
    sun::{self, SunEvent},
};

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

/// Informations nécessaires à la validation (équipements et caméras existants).
#[derive(Debug, Default)]
pub struct ValidationContext {
    /// Position de la maison, requise par le déclencheur et la condition soleil.
    pub location: Option<sun::Location>,
    pub devices: HashMap<Uuid, (String, ShutterCapabilities)>,
    /// Caméras, avec leurs moyens de détection.
    pub cameras: HashMap<Uuid, CameraFeatures>,
}

/// Moyens de détection d'une caméra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraFeatures {
    /// Événements ONVIF : mouvement, personne et photo.
    pub onvif: bool,
    /// Analyse de l'image : mouvement et photo.
    pub motion: bool,
}

impl CameraFeatures {
    pub fn detects(self, detection: Detection) -> bool {
        self.onvif || (self.motion && detection == Detection::Motion)
    }

    pub fn photo(self) -> bool {
        self.onvif || self.motion
    }
}

pub async fn load_context(db: &PgPool) -> Result<ValidationContext, sqlx::Error> {
    let weather: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'weather'")
        .fetch_optional(db)
        .await?;
    let location = weather
        .and_then(|v| serde_json::from_value::<WeatherSettings>(v).ok())
        .and_then(|w| sun::Location::from_settings(&w));
    let rows: Vec<(Uuid, String, Value)> = sqlx::query_as("SELECT id, kind, capabilities FROM devices")
        .fetch_all(db)
        .await?;
    let cameras: Vec<(Uuid, bool, bool)> = sqlx::query_as("SELECT id, onvif_enabled, motion_detection FROM cameras")
        .fetch_all(db)
        .await?;
    Ok(ValidationContext {
        location,
        devices: rows
            .into_iter()
            .map(|(id, kind, caps)| (id, (kind, serde_json::from_value(caps).unwrap_or_default())))
            .collect(),
        cameras: cameras
            .into_iter()
            .map(|(id, onvif, motion)| (id, CameraFeatures { onvif, motion }))
            .collect(),
    })
}

pub fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// Décalage maximal par rapport au lever ou au coucher du soleil.
pub const MAX_SUN_OFFSET_MINUTES: i32 = 180;

const MISSING_LOCATION: &str = "renseignez la position de la maison (Configuration › Météo)";

/// Niveaux de « Si / Sinon » imbriqués au plus.
pub const MAX_BRANCH_DEPTH: usize = 3;

/// Actions d'un scénario au plus, branches comprises.
pub const MAX_TOTAL_ACTIONS: usize = 40;

/// Actions d'une même suite (scénario ou branche) au plus.
const MAX_ACTIONS: usize = 10;

const ENABLE_ONVIF: &str = "activez la détection ONVIF de cette caméra (Configuration › Caméras)";
const ENABLE_DETECTION: &str =
    "activez la détection ONVIF ou l'analyse de l'image de cette caméra (Configuration › Caméras)";

/// Caméra devant détecter le mouvement ou les personnes.
fn detecting_camera(ctx: &ValidationContext, id: &Uuid, detection: Detection) -> Option<&'static str> {
    match ctx.cameras.get(id) {
        None => Some("caméra introuvable"),
        Some(f) if f.detects(detection) => None,
        Some(_) if detection == Detection::Person => Some(ENABLE_ONVIF),
        Some(_) => Some(ENABLE_DETECTION),
    }
}

/// Caméra devant fournir une photo.
fn photo_camera_error(ctx: &ValidationContext, id: &Uuid) -> Option<&'static str> {
    match ctx.cameras.get(id) {
        None => Some("caméra introuvable"),
        Some(f) if f.photo() => None,
        Some(_) => Some(ENABLE_DETECTION),
    }
}

pub fn validate_definition(def: &Definition, ctx: &ValidationContext) -> Vec<FieldError> {
    let mut errors = Vec::new();
    let mut err = |field: String, msg: &str| errors.push(FieldError::new(field, msg));
    let device_exists = |id: &Uuid| ctx.devices.contains_key(id);

    match &def.trigger {
        Trigger::Measurement {
            device_id, kind, value, ..
        } => {
            if !device_exists(device_id) {
                err("definition.trigger.device_id".into(), "équipement introuvable");
            }
            if validate_kind_name(kind).is_err() {
                err("definition.trigger.kind".into(), "type de mesure invalide");
            }
            if !value.is_finite() {
                err("definition.trigger.value".into(), "valeur numérique attendue");
            }
        }
        Trigger::Schedule { at, days } => {
            if parse_hhmm(at).is_none() {
                err("definition.trigger.at".into(), "heure au format HH:MM attendue");
            }
            if days.iter().any(|d| !(1..=7).contains(d)) {
                err("definition.trigger.days".into(), "jours de 1 (lundi) à 7 (dimanche)");
            }
        }
        Trigger::Interval { minutes } => {
            if !(1..=1440).contains(minutes) {
                err("definition.trigger.minutes".into(), "entre 1 et 1440 minutes");
            }
        }
        Trigger::Sun {
            offset_minutes, days, ..
        } => {
            if ctx.location.is_none() {
                err("definition.trigger".into(), MISSING_LOCATION);
            }
            if !(-MAX_SUN_OFFSET_MINUTES..=MAX_SUN_OFFSET_MINUTES).contains(offset_minutes) {
                err(
                    "definition.trigger.offset_minutes".into(),
                    &format!("décalage de {MAX_SUN_OFFSET_MINUTES} minutes au plus, avant ou après"),
                );
            }
            if days.iter().any(|d| !(1..=7).contains(d)) {
                err("definition.trigger.days".into(), "jours de 1 (lundi) à 7 (dimanche)");
            }
        }
        Trigger::Alert { kind } => {
            if kind.as_deref().is_some_and(|k| !ALERT_KINDS.contains(&k)) {
                err("definition.trigger.kind".into(), "type d'alerte inconnu");
            }
        }
        Trigger::Camera { camera_id, event } => match (camera_id, event.detection()) {
            (Some(id), Some(detection)) => {
                if let Some(msg) = detecting_camera(ctx, id, detection) {
                    err("definition.trigger.camera_id".into(), msg);
                }
            }
            (Some(id), None) => {
                if !ctx.cameras.contains_key(id) {
                    err("definition.trigger.camera_id".into(), "caméra introuvable");
                }
            }
            (None, Some(detection)) => {
                if !ctx.cameras.values().any(|f| f.detects(detection)) {
                    err(
                        "definition.trigger.event".into(),
                        match detection {
                            Detection::Person => "aucune caméra n'a la détection ONVIF activée",
                            Detection::Motion => {
                                "aucune caméra ne détecte les mouvements (ONVIF ou analyse de l'image)"
                            }
                        },
                    );
                }
            }
            (None, None) => {}
        },
        Trigger::HouseMode { .. } => {}
    }

    let mut checker = Checker {
        ctx,
        trigger: &def.trigger,
        errors,
        count: 0,
    };
    checker.conditions(&def.conditions, "definition.conditions");
    if def.actions.is_empty() || def.actions.len() > MAX_ACTIONS {
        checker.err("definition.actions", "entre 1 et 10 actions");
    }
    let total_delay = checker.actions(&def.actions, "definition.actions", 0);
    if checker.count > MAX_TOTAL_ACTIONS {
        checker.err(
            "definition.actions",
            &format!("{MAX_TOTAL_ACTIONS} actions au plus, branches comprises"),
        );
    }
    if total_delay > 3600 {
        checker.err("definition.actions", "durée cumulée des délais limitée à 1 heure");
    }
    checker.errors
}

/// Validation des conditions et des actions, branches comprises.
struct Checker<'a> {
    ctx: &'a ValidationContext,
    trigger: &'a Trigger,
    errors: Vec<FieldError>,
    /// Actions rencontrées, branches comprises.
    count: usize,
}

impl Checker<'_> {
    fn err(&mut self, field: impl Into<String>, msg: &str) {
        self.errors.push(FieldError::new(field, msg));
    }

    fn conditions(&mut self, conditions: &[Condition], prefix: &str) {
        let ctx = self.ctx;
        if conditions.len() > 10 {
            self.err(prefix, "10 conditions maximum");
        }
        for (i, c) in conditions.iter().enumerate() {
            let p = format!("{prefix}.{i}");
            match c {
                Condition::Measurement {
                    device_id, kind, value, ..
                } => {
                    if !ctx.devices.contains_key(device_id) {
                        self.err(format!("{p}.device_id"), "équipement introuvable");
                    }
                    if validate_kind_name(kind).is_err() {
                        self.err(format!("{p}.kind"), "type de mesure invalide");
                    }
                    if !value.is_finite() {
                        self.err(format!("{p}.value"), "valeur numérique attendue");
                    }
                }
                Condition::TimeBetween { start, end } => {
                    if parse_hhmm(start).is_none() || parse_hhmm(end).is_none() {
                        self.err(p, "heures au format HH:MM attendues");
                    }
                }
                Condition::Daylight { .. } => {
                    if ctx.location.is_none() {
                        self.err(p, MISSING_LOCATION);
                    }
                }
                Condition::Weather { field, value, .. } => {
                    if !WEATHER_FIELDS.contains(&field.as_str()) && !POLLEN_VARIABLES.contains(&field.as_str()) {
                        self.err(format!("{p}.field"), "donnée météo inconnue");
                    }
                    if !value.is_finite() {
                        self.err(format!("{p}.value"), "valeur numérique attendue");
                    }
                }
                Condition::SensorFresh { device_id } => {
                    if !ctx.devices.contains_key(device_id) {
                        self.err(format!("{p}.device_id"), "équipement introuvable");
                    }
                }
                Condition::CameraActivity {
                    camera_id,
                    detection,
                    within_minutes,
                    ..
                } => {
                    if let Some(msg) = detecting_camera(ctx, camera_id, *detection) {
                        self.err(format!("{p}.camera_id"), msg);
                    }
                    if !(1..=1440).contains(within_minutes) {
                        self.err(format!("{p}.within_minutes"), "entre 1 et 1440 minutes");
                    }
                }
                Condition::HouseMode { modes } => {
                    if modes.is_empty() {
                        self.err(format!("{p}.modes"), "au moins un mode attendu");
                    }
                }
            }
        }
    }

    /// Valide une suite d'actions de profondeur `depth` (0 : le scénario) et
    /// renvoie la durée de ses délais, branche la plus longue pour un « Si / Sinon ».
    fn actions(&mut self, actions: &[Action], prefix: &str, depth: usize) -> u32 {
        let ctx = self.ctx;
        self.count += actions.len();
        let mut total_delay = 0u32;
        for (i, a) in actions.iter().enumerate() {
            let p = format!("{prefix}.{i}");
            match a {
                Action::Notify {
                    message,
                    severity,
                    photo,
                } => {
                    if message.trim().is_empty() || message.chars().count() > 500 {
                        self.err(format!("{p}.message"), "message de 1 à 500 caractères");
                    }
                    if *severity == Severity::Debug {
                        self.err(format!("{p}.severity"), "gravité trop basse pour une notification");
                    }
                    match (photo, self.trigger) {
                        (Some(PhotoSource::Camera { camera_id }), _) => {
                            if let Some(msg) = photo_camera_error(ctx, camera_id) {
                                self.err(format!("{p}.photo.camera_id"), msg);
                            }
                        }
                        (
                            Some(PhotoSource::Trigger),
                            Trigger::Camera {
                                event: CameraEvent::Offline,
                                ..
                            },
                        ) => self.err(
                            format!("{p}.photo"),
                            "photo impossible : la caméra du déclencheur est hors ligne",
                        ),
                        (Some(PhotoSource::Trigger), Trigger::Camera { .. }) | (None, _) => {}
                        (Some(PhotoSource::Trigger), _) => self.err(
                            format!("{p}.photo"),
                            "« caméra du déclencheur » exige un déclencheur caméra",
                        ),
                    }
                }
                Action::LogEvent { message } => {
                    if message.trim().is_empty() || message.chars().count() > 500 {
                        self.err(format!("{p}.message"), "message de 1 à 500 caractères");
                    }
                }
                Action::DeviceCommand {
                    device_id,
                    command,
                    value,
                } => match (ctx.devices.get(device_id), command) {
                    (None, _) => self.err(format!("{p}.device_id"), "équipement introuvable"),
                    (Some((kind, caps)), DeviceCommand::Shutter(command)) if kind == "shutter" => {
                        let supported = match command {
                            ShutterCommand::Open => caps.open,
                            ShutterCommand::Close => caps.close,
                            ShutterCommand::Stop => caps.stop,
                            ShutterCommand::SetPosition => caps.position,
                        };
                        if !supported {
                            self.err(format!("{p}.command"), "commande non prise en charge par l'équipement");
                        }
                        if *command == ShutterCommand::SetPosition && !value.is_some_and(|v| (0.0..=100.0).contains(&v))
                        {
                            self.err(format!("{p}.value"), "position de 0 à 100 requise");
                        }
                    }
                    (Some((kind, _)), DeviceCommand::Switch(_)) if kind == "switch" => {}
                    // L'effet d'une impulsion dépend de l'état de la motorisation :
                    // seuls « ouvrir », « fermer » et « arrêter » sont sûrs sans
                    // personne pour regarder.
                    (Some((kind, _)), command) if gate::is_gate_kind(kind) => match command.as_gate() {
                        Some(GateCommand::Open | GateCommand::Close | GateCommand::Stop) => {}
                        Some(GateCommand::Pulse | GateCommand::Pedestrian) => self.err(
                            format!("{p}.command"),
                            "commande réservée à l'interface : effet selon l'état de la motorisation",
                        ),
                        None => self.err(
                            format!("{p}.command"),
                            "commande incompatible avec ce type d'équipement",
                        ),
                    },
                    (Some((kind, _)), _) if kind == "shutter" || kind == "switch" => self.err(
                        format!("{p}.command"),
                        "commande incompatible avec ce type d'équipement",
                    ),
                    (Some(_), _) => self.err(
                        format!("{p}.device_id"),
                        "seuls les volets, portes de garage, portails, prises et interrupteurs sont commandables",
                    ),
                },
                Action::Delay { seconds } => {
                    if !(1..=3600).contains(seconds) {
                        self.err(format!("{p}.seconds"), "entre 1 et 3600 secondes");
                    }
                    total_delay = total_delay.saturating_add(*seconds);
                }
                Action::RecordCamera { camera_id, seconds } => {
                    if !ctx.cameras.contains_key(camera_id) {
                        self.err(format!("{p}.camera_id"), "caméra introuvable");
                    }
                    if seconds.is_some_and(|s| !(MIN_RECORDING_SECONDS..=MAX_RECORDING_SECONDS).contains(&s)) {
                        self.err(
                            format!("{p}.seconds"),
                            &format!("entre {MIN_RECORDING_SECONDS} et {MAX_RECORDING_SECONDS} secondes"),
                        );
                    }
                }
                Action::SetHouseMode { .. } => {}
                Action::If {
                    conditions,
                    then,
                    otherwise,
                } => {
                    if depth >= MAX_BRANCH_DEPTH {
                        self.err(
                            p.clone(),
                            &format!("{MAX_BRANCH_DEPTH} niveaux de « Si / Sinon » imbriqués au plus"),
                        );
                    }
                    if conditions.is_empty() {
                        self.err(format!("{p}.conditions"), "au moins une condition attendue");
                    }
                    self.conditions(conditions, &format!("{p}.conditions"));
                    if then.is_empty() && otherwise.is_empty() {
                        self.err(p.clone(), "au moins une action, si la condition est remplie ou sinon");
                    }
                    for (branch, key) in [(then, "then"), (otherwise, "else")] {
                        if branch.len() > MAX_ACTIONS {
                            self.err(format!("{p}.{key}"), "10 actions maximum");
                        }
                    }
                    let then_delay = self.actions(then, &format!("{p}.then"), depth + 1);
                    let else_delay = self.actions(otherwise, &format!("{p}.else"), depth + 1);
                    total_delay = total_delay.saturating_add(then_delay.max(else_delay));
                }
            }
        }
        total_delay
    }
}

pub async fn validate_input(db: &PgPool, input: &RuleInput) -> AppResult<()> {
    let ctx = load_context(db).await?;
    let mut v = Validator::new();
    v.extend(validate_fields(
        &input.name,
        input.description.as_deref(),
        input.min_interval_seconds,
    ));
    v.extend(validate_definition(&input.definition, &ctx));
    v.finish()
}

/// Nom, description et intervalle minimal d'un scénario (hors définition).
pub fn validate_fields(name: &str, description: Option<&str>, min_interval_seconds: i32) -> Vec<FieldError> {
    let mut v = Validator::new();
    v.name("name", name, 120);
    if let Some(d) = description {
        v.check(d.chars().count() <= 1000, "description", "1000 caractères maximum");
    }
    v.check(
        (10..=86_400).contains(&min_interval_seconds),
        "min_interval_seconds",
        "entre 10 secondes et 24 heures",
    );
    v.into_errors()
}

const SELECT_RULE: &str = "SELECT id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at FROM automation_rules";

pub async fn list_rules(db: &PgPool) -> Result<Vec<RuleRow>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_RULE} ORDER BY name"))
        .fetch_all(db)
        .await
}

pub async fn create_rule(db: &PgPool, input: RuleInput) -> AppResult<RuleRow> {
    validate_input(db, &input).await?;
    Ok(sqlx::query_as("INSERT INTO automation_rules (id, name, description, enabled, definition, min_interval_seconds)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at")
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(input.description.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.definition).map_err(anyhow::Error::from)?)
    .bind(input.min_interval_seconds)
    .fetch_one(db)
    .await?)
}

pub async fn update_rule(db: &PgPool, id: Uuid, input: RuleInput) -> AppResult<RuleRow> {
    validate_input(db, &input).await?;
    sqlx::query_as(
        "UPDATE automation_rules SET name = $2, description = $3, enabled = $4, definition = $5, min_interval_seconds = $6, updated_at = now()
         WHERE id = $1
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(input.description.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.definition).map_err(anyhow::Error::from)?)
    .bind(input.min_interval_seconds)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("scénario"))
}

/// Active ou désactive une règle ; l'activation exige une définition valide.
pub async fn set_enabled(db: &PgPool, id: Uuid, enabled: bool) -> AppResult<RuleRow> {
    let rule: RuleRow = sqlx::query_as(&format!("{SELECT_RULE} WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("scénario"))?;
    if enabled {
        let def: Definition = serde_json::from_value(rule.definition.clone())
            .map_err(|e| AppError::BadRequest(format!("définition illisible : {e}")))?;
        let errors = validate_definition(&def, &load_context(db).await?);
        if !errors.is_empty() {
            return Err(AppError::Validation(errors));
        }
    }
    Ok(sqlx::query_as(
        "UPDATE automation_rules SET enabled = $2, updated_at = now() WHERE id = $1
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at",
    )
    .bind(id)
    .bind(enabled)
    .fetch_one(db)
    .await?)
}

pub async fn delete_rule(db: &PgPool, id: Uuid) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM automation_rules WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("scénario"));
    }
    Ok(())
}

pub async fn list_runs(db: &PgPool, rule_id: Option<Uuid>, limit: i64) -> Result<Vec<RunRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, rule_id, started_at, finished_at, status, trigger_info, result, error FROM automation_runs
         WHERE ($1::uuid IS NULL OR rule_id = $1) ORDER BY started_at DESC LIMIT $2",
    )
    .bind(rule_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await
}

// ---------------------------------------------------------------------------
// Évaluation
// ---------------------------------------------------------------------------

/// Contexte d'évaluation des conditions (fonctions injectées pour les tests).
pub type MeasurementLookup<'a> = &'a (dyn Fn(Uuid, &str) -> Option<(f64, Freshness)> + Sync);
pub type WeatherLookup<'a> = &'a (dyn Fn(&str) -> Option<f64> + Sync);
pub type CameraLookup<'a> = &'a (dyn Fn(Uuid) -> Option<CameraActivity> + Sync);

pub struct EvalContext<'a> {
    pub now: DateTime<Utc>,
    pub local_time: NaiveTime,
    pub measurement: MeasurementLookup<'a>,
    pub weather: WeatherLookup<'a>,
    pub camera: CameraLookup<'a>,
    pub house_mode: HouseMode,
    /// Il fait jour ; `None` sans position de la maison.
    pub daylight: Option<bool>,
}

pub fn time_between(now: NaiveTime, start: NaiveTime, end: NaiveTime) -> bool {
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

pub fn eval_condition(cond: &Condition, ctx: &EvalContext<'_>) -> Result<bool, String> {
    match cond {
        Condition::Measurement {
            device_id,
            kind,
            op,
            value,
        } => match (ctx.measurement)(*device_id, kind) {
            Some((v, Freshness::Fresh)) => Ok(op.eval(v, *value)),
            Some(_) => Err(format!("mesure {kind} trop ancienne pour être évaluée")),
            None => Err(format!("aucune mesure {kind} disponible")),
        },
        Condition::TimeBetween { start, end } => {
            let (Some(s), Some(e)) = (parse_hhmm(start), parse_hhmm(end)) else {
                return Err("horaire invalide".into());
            };
            Ok(time_between(ctx.local_time, s, e))
        }
        Condition::Daylight { daylight } => match ctx.daylight {
            Some(d) => Ok(d == *daylight),
            None => Err(MISSING_LOCATION.into()),
        },
        Condition::Weather { field, op, value } => match (ctx.weather)(field) {
            Some(v) => Ok(op.eval(v, *value)),
            None => Err(format!("donnée météo « {field} » indisponible")),
        },
        Condition::SensorFresh { device_id } => {
            Ok((ctx.measurement)(*device_id, "temperature").is_some_and(|(_, f)| f == Freshness::Fresh))
        }
        Condition::CameraActivity {
            camera_id,
            detection,
            within_minutes,
            detected,
        } => {
            let activity = (ctx.camera)(*camera_id).ok_or("détection inactive pour cette caméra")?;
            Ok(activity.recent(*detection, *within_minutes, ctx.now)? == *detected)
        }
        Condition::HouseMode { modes } => Ok(modes.contains(&ctx.house_mode)),
    }
}

#[derive(Debug, Clone)]
pub struct MeasurementSignal {
    pub device_id: Uuid,
    pub kind: String,
    pub value: f64,
}

#[derive(Debug, Clone)]
pub enum Signal {
    Measurement(MeasurementSignal),
    Alert {
        kind: String,
        message: String,
    },
    Camera {
        camera_id: Uuid,
        camera_name: String,
        event: CameraEvent,
    },
    HouseMode {
        mode: HouseMode,
        previous: HouseMode,
    },
}

#[derive(Clone)]
pub struct AutomationHandle {
    tx: mpsc::Sender<Signal>,
    reload: Arc<Notify>,
}

impl AutomationHandle {
    pub fn new() -> (Self, mpsc::Receiver<Signal>) {
        let (tx, rx) = mpsc::channel(512);
        (
            Self {
                tx,
                reload: Arc::new(Notify::new()),
            },
            rx,
        )
    }

    pub fn notify_measurement(&self, signal: MeasurementSignal) {
        let _ = self.tx.try_send(Signal::Measurement(signal));
    }

    pub fn notify_camera(&self, camera_id: Uuid, camera_name: &str, event: CameraEvent) {
        let _ = self.tx.try_send(Signal::Camera {
            camera_id,
            camera_name: camera_name.to_string(),
            event,
        });
    }

    pub fn notify_house_mode(&self, mode: HouseMode, previous: HouseMode) {
        let _ = self.tx.try_send(Signal::HouseMode { mode, previous });
    }

    /// Les alertes issues d'une automatisation ne déclenchent pas d'autre règle.
    pub fn notify_alert(&self, alert: &AlertRecord) {
        if alert.source.starts_with("automation") {
            return;
        }
        let _ = self.tx.try_send(Signal::Alert {
            kind: alert.kind.clone(),
            message: alert.message.clone(),
        });
    }

    pub fn request_reload(&self) {
        self.reload.notify_one();
    }
}

/// Plafond global d'exécutions sur une fenêtre glissante d'une minute.
#[derive(Debug, Default)]
pub struct RateLimiter {
    timestamps: Vec<DateTime<Utc>>,
}

impl RateLimiter {
    pub fn allow(&mut self, now: DateTime<Utc>, max_per_minute: u32) -> bool {
        self.timestamps.retain(|t| (now - *t).num_seconds() < 60);
        if self.timestamps.len() as u32 >= max_per_minute {
            return false;
        }
        self.timestamps.push(now);
        true
    }
}

struct LoadedRule {
    row: RuleRow,
    def: Definition,
}

async fn load_rules(db: &PgPool) -> Vec<LoadedRule> {
    match sqlx::query_as::<_, RuleRow>(&format!("{SELECT_RULE} WHERE enabled"))
        .fetch_all(db)
        .await
    {
        Ok(rows) => rows
            .into_iter()
            .filter_map(|row| match serde_json::from_value(row.definition.clone()) {
                Ok(def) => Some(LoadedRule { row, def }),
                Err(e) => {
                    tracing::warn!(regle = %row.name, erreur = %e, "scénario illisible ignoré");
                    None
                }
            })
            .collect(),
        Err(e) => {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "chargement des scénarios impossible");
            Vec::new()
        }
    }
}

fn timezone(app: &AppState) -> chrono_tz::Tz {
    app.settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris)
}

fn local_now(app: &AppState) -> chrono::NaiveDateTime {
    Utc::now().with_timezone(&timezone(app)).naive_local()
}

/// Événement solaire dont l'heure de déclenchement vient d'être atteinte
/// (fenêtre de 90 s, comme les horaires) : sa date locale et son instant. Le
/// décalage peut faire tomber le déclenchement la veille ou le lendemain.
pub fn sun_trigger_due(
    today: NaiveDate,
    now: DateTime<Utc>,
    location: sun::Location,
    event: SunEvent,
    offset_minutes: i32,
) -> Option<(NaiveDate, DateTime<Utc>)> {
    [today.pred_opt()?, today, today.succ_opt()?]
        .into_iter()
        .find_map(|date| {
            let at = sun::event_time(date, location, event, offset_minutes)?;
            (0..90).contains(&(now - at).num_seconds()).then_some((date, at))
        })
}

pub async fn run_engine(app: AppState, mut rx: mpsc::Receiver<Signal>, shutdown: CancellationToken) {
    let mut rules = load_rules(&app.db).await;
    let mut edges: HashMap<Uuid, bool> = HashMap::new();
    let mut schedule_fired: HashMap<Uuid, String> = HashMap::new();
    let mut last_fire: HashMap<Uuid, DateTime<Utc>> = rules
        .iter()
        .filter_map(|r| r.row.last_run_at.map(|t| (r.row.id, t)))
        .collect();
    let started = Utc::now();
    let mut limiter = RateLimiter::default();
    let running: Arc<Mutex<HashSet<Uuid>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    let reload = app.automation.reload.clone();

    loop {
        let mut to_fire: Vec<(usize, Value)> = Vec::new();
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = reload.notified() => {
                rules = load_rules(&app.db).await;
                let ids: HashSet<Uuid> = rules.iter().map(|r| r.row.id).collect();
                edges.retain(|id, _| ids.contains(id));
                continue;
            }
            maybe = rx.recv() => {
                let Some(signal) = maybe else { return };
                for (i, rule) in rules.iter().enumerate() {
                    match (&rule.def.trigger, &signal) {
                        (Trigger::Measurement { device_id, kind, op, value }, Signal::Measurement(m))
                            if *device_id == m.device_id && *kind == m.kind =>
                        {
                            let active = op.eval(m.value, *value);
                            let was = edges.insert(rule.row.id, active).unwrap_or(false);
                            if active && !was {
                                to_fire.push((i, json!({"type": "measurement", "kind": m.kind, "value": m.value})));
                            }
                        }
                        (Trigger::Alert { kind }, Signal::Alert { kind: alert_kind, message })
                            if kind.as_ref().is_none_or(|k| k == alert_kind) =>
                        {
                            to_fire.push((i, json!({"type": "alert", "kind": alert_kind, "message": message})));
                        }
                        (Trigger::Camera { camera_id, event }, Signal::Camera { camera_id: id, camera_name, event: ev })
                            if event == ev && camera_id.is_none_or(|c| c == *id) =>
                        {
                            to_fire.push((
                                i,
                                json!({"type": "camera", "camera_id": id, "camera_name": camera_name, "event": ev}),
                            ));
                        }
                        (Trigger::HouseMode { mode }, Signal::HouseMode { mode: m, previous })
                            if mode.is_none_or(|x| x == *m) =>
                        {
                            to_fire.push((i, json!({"type": "house_mode", "mode": m, "previous": previous})));
                        }
                        _ => {}
                    }
                }
            }
            _ = tick.tick() => {
                let tz = timezone(&app);
                let now = Utc::now();
                let local = now.with_timezone(&tz).naive_local();
                let location = sun::Location::from_settings(&app.settings.get().weather);
                for (i, rule) in rules.iter().enumerate() {
                    match &rule.def.trigger {
                        Trigger::Schedule { at, days } => {
                            let Some(at_time) = parse_hhmm(at) else { continue };
                            let weekday = local.weekday().number_from_monday() as u8;
                            let day_ok = days.is_empty() || days.contains(&weekday);
                            let key = local.date().to_string();
                            let in_window = local.time() >= at_time && (local.time() - at_time).num_seconds() < 90;
                            if day_ok && in_window && schedule_fired.get(&rule.row.id) != Some(&key) {
                                schedule_fired.insert(rule.row.id, key);
                                to_fire.push((i, json!({"type": "schedule", "at": at})));
                            }
                        }
                        Trigger::Interval { minutes } => {
                            let reference = last_fire.get(&rule.row.id).copied().unwrap_or(started);
                            if (now - reference).num_seconds() >= i64::from(*minutes) * 60 {
                                to_fire.push((i, json!({"type": "interval", "minutes": minutes})));
                            }
                        }
                        Trigger::Sun { event, offset_minutes, days } => {
                            let Some(location) = location else { continue };
                            let Some((date, at)) = sun_trigger_due(local.date(), now, location, *event, *offset_minutes)
                            else {
                                continue;
                            };
                            let weekday = date.weekday().number_from_monday() as u8;
                            let key = date.to_string();
                            if (days.is_empty() || days.contains(&weekday)) && schedule_fired.get(&rule.row.id) != Some(&key) {
                                schedule_fired.insert(rule.row.id, key);
                                to_fire.push((
                                    i,
                                    json!({
                                        "type": "sun",
                                        "event": event,
                                        "offset_minutes": offset_minutes,
                                        "at": at.with_timezone(&tz).format("%H:%M").to_string(),
                                    }),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        for (i, trigger_info) in to_fire {
            let rule = &rules[i];
            let now = Utc::now();
            let id = rule.row.id;
            if running.lock().expect("verrou scénarios").contains(&id) {
                continue;
            }
            if last_fire
                .get(&id)
                .is_some_and(|t| (now - *t).num_seconds() < i64::from(rule.row.min_interval_seconds))
            {
                tracing::debug!(regle = %rule.row.name, "déclenchement ignoré : intervalle minimal non écoulé");
                continue;
            }
            let max = app.settings.get().automation.max_runs_per_minute;
            if !limiter.allow(now, max) {
                record_run(
                    &app,
                    id,
                    now,
                    "blocked",
                    &trigger_info,
                    json!([]),
                    Some("plafond global d'exécutions atteint"),
                )
                .await;
                app.events.warn(
                    Category::Automation,
                    "automation",
                    format!("Scénario « {} » bloqué : trop d'exécutions par minute", rule.row.name),
                );
                continue;
            }
            last_fire.insert(id, now);
            running.lock().expect("verrou scénarios").insert(id);
            let app2 = app.clone();
            let running2 = running.clone();
            let name = rule.row.name.clone();
            let def = rule.def.clone();
            tokio::spawn(async move {
                execute(&app2, id, &name, &def, trigger_info).await;
                running2.lock().expect("verrou scénarios").remove(&id);
            });
        }
    }
}

async fn record_run(
    app: &AppState,
    rule_id: Uuid,
    started: DateTime<Utc>,
    status: &str,
    trigger: &Value,
    result: Value,
    error: Option<&str>,
) {
    let r = sqlx::query(
        "INSERT INTO automation_runs (rule_id, started_at, finished_at, status, trigger_info, result, error) VALUES ($1, $2, now(), $3, $4, $5, $6)",
    )
    .bind(rule_id)
    .bind(started)
    .bind(status)
    .bind(trigger)
    .bind(&result)
    .bind(error)
    .execute(&app.db)
    .await;
    if let Err(e) = r {
        tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "journal d'exécution non enregistré");
    }
    if status != "skipped" {
        let _ = sqlx::query("UPDATE automation_rules SET last_run_at = $2 WHERE id = $1")
            .bind(rule_id)
            .bind(started)
            .execute(&app.db)
            .await;
    }
    app.hub.publish(
        "automation_run",
        &json!({ "rule_id": rule_id, "status": status, "started_at": started }),
    );
}

/// Remplace `{camera}` par le nom de la caméra à l'origine du déclenchement.
pub fn render_message(message: &str, trigger_info: &Value) -> String {
    match trigger_info.get("camera_name").and_then(Value::as_str) {
        Some(camera) => message.replace("{camera}", camera),
        None => message.to_string(),
    }
}

fn photo_camera(from: PhotoSource, trigger_info: &Value) -> Option<Uuid> {
    match from {
        PhotoSource::Camera { camera_id } => Some(camera_id),
        PhotoSource::Trigger => trigger_info
            .get("camera_id")
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok()),
    }
}

/// Évalue des conditions dans l'ordre, jusqu'à la première non remplie, avec
/// l'heure, les mesures et le mode de la maison du moment.
fn check_conditions(app: &AppState, conditions: &[Condition]) -> (Vec<Value>, Result<bool, String>) {
    let now = Utc::now();
    let local_date_time = local_now(app);
    let daylight = sun::Location::from_settings(&app.settings.get().weather)
        .map(|location| sun::is_daylight(local_date_time.date(), location, now));
    let measurement = |device_id: Uuid, kind: &str| {
        let r = app.sensors.current(device_id, kind)?;
        let view = app.sensors.view(device_id, Utc::now());
        let (stale, offline) = view
            .map(|v| (v.stale_after_seconds, v.offline_after_seconds))
            .unwrap_or((7200, 21600));
        Some((
            r.value,
            compute_freshness(Some((r.ts, r.ts_source)), Utc::now(), stale, offline),
        ))
    };
    let weather = |field: &str| app.weather.current_value(field);
    let camera = |id: Uuid| app.cameras.activity(id);
    let ctx = EvalContext {
        now,
        local_time: local_date_time.time(),
        measurement: &measurement,
        weather: &weather,
        camera: &camera,
        house_mode: app.house.mode(),
        daylight,
    };

    let mut results = Vec::new();
    for c in conditions {
        match eval_condition(c, &ctx) {
            Ok(true) => results.push(json!({"ok": true})),
            Ok(false) => {
                results.push(json!({"ok": false}));
                return (results, Ok(false));
            }
            Err(e) => {
                results.push(json!({"ok": false, "error": e}));
                return (results, Err(e));
            }
        }
    }
    (results, Ok(true))
}

/// Exécute une règle : conditions puis actions, avec journal détaillé.
pub async fn execute(app: &AppState, rule_id: Uuid, name: &str, def: &Definition, trigger_info: Value) {
    let started = Utc::now();
    let (condition_results, outcome) = check_conditions(app, &def.conditions);
    if outcome != Ok(true) {
        record_run(
            app,
            rule_id,
            started,
            "skipped",
            &trigger_info,
            json!({"conditions": condition_results}),
            outcome.err().as_deref(),
        )
        .await;
        return;
    }

    let source = format!("automation:{rule_id}");
    let mut run = Run {
        app,
        name,
        source: &source,
        trigger_info: &trigger_info,
        ok: 0,
        failed: 0,
        blocked: 0,
    };
    let results = run_actions(&mut run, &def.actions).await;
    let Run {
        ok, failed, blocked, ..
    } = run;
    let status = match (ok, failed, blocked) {
        (_, 0, 0) => "success",
        (0, _, b) if b > 0 && failed == 0 => "blocked",
        (0, _, _) => "failed",
        _ => "partial",
    };
    app.events.emit(NewEvent::new(
        Category::Automation,
        if status == "success" {
            Severity::Info
        } else {
            Severity::Warning
        },
        &source,
        format!("Scénario « {name} » exécuté ({status})"),
    ));
    record_run(
        app,
        rule_id,
        started,
        status,
        &trigger_info,
        json!({"conditions": condition_results, "actions": results}),
        None,
    )
    .await;
}

/// Exécution en cours d'une règle : identité et bilan des actions.
struct Run<'a> {
    app: &'a AppState,
    name: &'a str,
    source: &'a str,
    trigger_info: &'a Value,
    ok: u32,
    failed: u32,
    blocked: u32,
}

type ActionsFuture<'a> = Pin<Box<dyn Future<Output = Vec<Value>> + Send + 'a>>;

/// Exécute une suite d'actions dans l'ordre et renvoie leur compte rendu. Un
/// « Si / Sinon » évalue ses conditions quand il est atteint, après les délais
/// qui le précèdent ; son compte rendu contient celui de la branche suivie.
fn run_actions<'a>(run: &'a mut Run<'_>, actions: &'a [Action]) -> ActionsFuture<'a> {
    Box::pin(async move {
        let Run {
            app,
            name,
            source,
            trigger_info,
            ..
        } = *run;
        let mut results = Vec::new();
        for action in actions {
            match action {
                Action::Notify {
                    severity,
                    message,
                    photo,
                } => {
                    let message = render_message(message, trigger_info);
                    app.events.emit(NewEvent::new(
                        Category::Automation,
                        *severity,
                        source,
                        format!("{name} : {message}"),
                    ));
                    let (image, photo_error) = match photo {
                        None => (None, None),
                        Some(from) => match photo_camera(*from, trigger_info) {
                            Some(id) => match detection::snapshot(app, id).await {
                                Ok(bytes) => (Some(Arc::<[u8]>::from(bytes)), None),
                                Err(e) => (None, Some(e)),
                            },
                            None => (None, Some("caméra du déclencheur inconnue".to_string())),
                        },
                    };
                    let attached = image.is_some();
                    dispatch(
                        app,
                        Notification {
                            kind: NotificationKind::Automation,
                            title: name.to_string(),
                            message,
                            severity: *severity,
                            alert_id: None,
                            ts: Utc::now(),
                            image,
                        },
                    );
                    run.ok += 1;
                    match photo_error {
                        // Notification envoyée sans photo : exécution partielle.
                        Some(e) => {
                            run.failed += 1;
                            results.push(json!({"action": "notify", "status": "ok", "photo": "failed", "error": e}));
                        }
                        None if attached => {
                            results.push(json!({"action": "notify", "status": "ok", "photo": "attached"}))
                        }
                        None => results.push(json!({"action": "notify", "status": "ok"})),
                    }
                }
                Action::LogEvent { message } => {
                    let message = render_message(message, trigger_info);
                    app.events.emit(NewEvent::new(
                        Category::Automation,
                        Severity::Info,
                        source,
                        format!("{name} : {message}"),
                    ));
                    results.push(json!({"action": "log_event", "status": "ok"}));
                    run.ok += 1;
                }
                Action::DeviceCommand {
                    device_id,
                    command,
                    value,
                } => {
                    if app.settings.get().automation.emergency_stop {
                        run.blocked += 1;
                        results.push(
                            json!({"action": "device_command", "status": "blocked", "reason": "arrêt d'urgence actif"}),
                        );
                        app.events.emit(
                            NewEvent::new(
                                Category::Automation,
                                Severity::Warning,
                                source,
                                format!(
                                    "{name} : commande « {} » bloquée par l'arrêt d'urgence",
                                    command.label()
                                ),
                            )
                            .device(*device_id),
                        );
                        continue;
                    }
                    // « Fermer le garage à 22 h » alors qu'il est déjà fermé : rien
                    // à envoyer, ce n'est pas un échec.
                    if app.devices.gate_target_reached(*device_id, *command) {
                        run.ok += 1;
                        results.push(json!({"action": "device_command", "status": "unchanged", "reason": "état déjà atteint d'après le dernier état rapporté"}));
                        continue;
                    }
                    match app
                        .devices
                        .send_command(app, *device_id, *command, *value, source)
                        .await
                    {
                        Ok(record) => {
                            run.ok += 1;
                            results.push(
                                json!({"action": "device_command", "status": record.status, "command_id": record.id}),
                            );
                        }
                        Err(e) => {
                            run.failed += 1;
                            results
                                .push(json!({"action": "device_command", "status": "failed", "error": e.to_string()}));
                        }
                    }
                }
                Action::Delay { seconds } => {
                    tokio::time::sleep(Duration::from_secs((*seconds).into())).await;
                    results.push(json!({"action": "delay", "status": "ok"}));
                }
                Action::RecordCamera { camera_id, seconds } => {
                    match recording::start(app, *camera_id, *seconds, &format!("Scénario « {name} »"), source).await
                    {
                        Ok(row) => {
                            run.ok += 1;
                            results.push(json!({"action": "record_camera", "status": "ok", "recording_id": row.id}));
                        }
                        Err(e) => {
                            run.failed += 1;
                            results
                                .push(json!({"action": "record_camera", "status": "failed", "error": e.to_string()}));
                        }
                    }
                }
                Action::SetHouseMode { mode } => match house::set_mode(app, *mode, source).await {
                    Ok(_) => {
                        run.ok += 1;
                        results.push(json!({"action": "set_house_mode", "status": "ok", "mode": mode}));
                    }
                    Err(e) => {
                        run.failed += 1;
                        results.push(json!({"action": "set_house_mode", "status": "failed", "error": e.to_string()}));
                    }
                },
                Action::If {
                    conditions,
                    then,
                    otherwise,
                } => {
                    let (checks, outcome) = check_conditions(app, conditions);
                    match outcome {
                        Ok(met) => {
                            let branch = run_actions(run, if met { then } else { otherwise }).await;
                            results.push(json!({
                                "action": "if",
                                "status": "ok",
                                "branch": if met { "then" } else { "else" },
                                "conditions": checks,
                                "actions": branch,
                            }));
                        }
                        // Donnée indisponible : aucune des deux branches n'est sûre.
                        Err(e) => {
                            run.failed += 1;
                            results.push(json!({"action": "if", "status": "failed", "error": e, "conditions": checks}));
                        }
                    }
                }
            }
        }
        results
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::switch::SwitchCommand;

    fn ctx_with(devices: &[(Uuid, &str, ShutterCapabilities)]) -> ValidationContext {
        ValidationContext {
            location: None,
            devices: devices
                .iter()
                .map(|(id, k, c)| (*id, (k.to_string(), c.clone())))
                .collect(),
            cameras: HashMap::new(),
        }
    }

    #[test]
    fn camera_recording_action_is_validated() {
        let camera = Uuid::new_v4();
        let mut ctx = ValidationContext::default();
        ctx.cameras.insert(camera, CameraFeatures::default());
        let mk = |camera_id, seconds| Definition {
            trigger: Trigger::Alert { kind: None },
            conditions: vec![],
            actions: vec![Action::RecordCamera { camera_id, seconds }],
        };
        assert!(validate_definition(&mk(camera, None), &ctx).is_empty());
        assert!(validate_definition(&mk(camera, Some(120)), &ctx).is_empty());
        assert!(!validate_definition(&mk(camera, Some(2)), &ctx).is_empty());
        assert!(!validate_definition(&mk(Uuid::new_v4(), None), &ctx).is_empty());
        let parsed: Action =
            serde_json::from_value(json!({"type": "record_camera", "camera_id": camera, "seconds": 30})).unwrap();
        assert_eq!(
            parsed,
            Action::RecordCamera {
                camera_id: camera,
                seconds: Some(30)
            }
        );
    }

    fn notify(photo: Option<PhotoSource>) -> Action {
        Action::Notify {
            severity: Severity::Warning,
            message: "Mouvement : {camera}".into(),
            photo,
        }
    }

    #[test]
    fn camera_triggers_require_onvif_detection() {
        let (onvif, plain) = (Uuid::new_v4(), Uuid::new_v4());
        let mut ctx = ValidationContext::default();
        ctx.cameras.insert(
            onvif,
            CameraFeatures {
                onvif: true,
                motion: false,
            },
        );
        ctx.cameras.insert(plain, CameraFeatures::default());
        let mk = |camera_id, event| Definition {
            trigger: Trigger::Camera { camera_id, event },
            conditions: vec![],
            actions: vec![notify(Some(PhotoSource::Trigger))],
        };
        assert!(validate_definition(&mk(Some(onvif), CameraEvent::Motion), &ctx).is_empty());
        assert!(validate_definition(&mk(None, CameraEvent::Person), &ctx).is_empty());
        let errors = validate_definition(&mk(Some(plain), CameraEvent::Motion), &ctx);
        assert_eq!(errors[0].field, "definition.trigger.camera_id");
        // Hors ligne : pas de détection requise, mais pas de photo possible.
        let offline = validate_definition(&mk(Some(plain), CameraEvent::Offline), &ctx);
        assert_eq!(offline.len(), 1);
        assert_eq!(offline[0].field, "definition.actions.0.photo");
        assert!(!validate_definition(&mk(Some(Uuid::new_v4()), CameraEvent::Online), &ctx).is_empty());

        // Photo d'une caméra désignée, ou de « la caméra du déclencheur » sans déclencheur caméra.
        let mut def = mk(Some(onvif), CameraEvent::Motion);
        def.trigger = Trigger::Interval { minutes: 10 };
        assert_eq!(validate_definition(&def, &ctx)[0].field, "definition.actions.0.photo");
        def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: plain }))];
        assert_eq!(
            validate_definition(&def, &ctx)[0].field,
            "definition.actions.0.photo.camera_id"
        );
        def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: onvif }))];
        assert!(validate_definition(&def, &ctx).is_empty());

        ctx.cameras.insert(onvif, CameraFeatures::default());
        let errors = validate_definition(&mk(None, CameraEvent::Motion), &ctx);
        assert_eq!(errors[0].field, "definition.trigger.event");

        // Analyse de l'image : mouvement et photo, mais pas de détection de personne.
        let analysed = Uuid::new_v4();
        ctx.cameras.insert(
            analysed,
            CameraFeatures {
                onvif: false,
                motion: true,
            },
        );
        assert!(validate_definition(&mk(Some(analysed), CameraEvent::Motion), &ctx).is_empty());
        assert!(validate_definition(&mk(None, CameraEvent::Motion), &ctx).is_empty());
        let person = validate_definition(&mk(Some(analysed), CameraEvent::Person), &ctx);
        assert_eq!(person[0].field, "definition.trigger.camera_id");
        assert!(person[0].message.contains("ONVIF"));
        assert_eq!(
            validate_definition(&mk(None, CameraEvent::Person), &ctx)[0].field,
            "definition.trigger.event"
        );
        let mut def = mk(Some(analysed), CameraEvent::Offline);
        def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: analysed }))];
        def.conditions = vec![Condition::CameraActivity {
            camera_id: analysed,
            detection: Detection::Person,
            within_minutes: 5,
            detected: true,
        }];
        let errors = validate_definition(&def, &ctx);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].field, "definition.conditions.0.camera_id");

        let parsed: Definition = serde_json::from_value(json!({
            "trigger": {"type": "camera", "event": "motion"},
            "conditions": [{"type": "camera_activity", "camera_id": onvif, "within_minutes": 30, "detected": false}],
            "actions": [{"type": "notify", "message": "m", "photo": {"from": "camera", "camera_id": onvif}}]
        }))
        .unwrap();
        assert_eq!(
            parsed.conditions[0],
            Condition::CameraActivity {
                camera_id: onvif,
                detection: Detection::Motion,
                within_minutes: 30,
                detected: false
            }
        );
        assert_eq!(
            serde_json::to_value(notify(None)).unwrap(),
            json!({"type": "notify", "severity": "warning", "message": "Mouvement : {camera}"})
        );
    }

    #[test]
    fn camera_activity_condition_and_message_template() {
        let camera = Uuid::new_v4();
        let now = Utc::now();
        let activity = CameraActivity {
            listening: true,
            listening_since: Some(now - chrono::Duration::hours(2)),
            last_motion_at: Some(now - chrono::Duration::minutes(20)),
            ..CameraActivity::default()
        };
        let lookup = move |id: Uuid| (id == camera).then(|| activity.clone());
        let measurement = |_: Uuid, _: &str| None;
        let weather = |_: &str| None;
        let ctx = EvalContext {
            now,
            local_time: NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
            measurement: &measurement,
            weather: &weather,
            camera: &lookup,
            house_mode: HouseMode::Home,
            daylight: None,
        };
        let cond = |camera_id, within_minutes, detected| Condition::CameraActivity {
            camera_id,
            detection: Detection::Motion,
            within_minutes,
            detected,
        };
        assert_eq!(eval_condition(&cond(camera, 30, true), &ctx), Ok(true));
        assert_eq!(eval_condition(&cond(camera, 10, true), &ctx), Ok(false));
        assert_eq!(eval_condition(&cond(camera, 10, false), &ctx), Ok(true));
        assert!(eval_condition(&cond(Uuid::new_v4(), 10, false), &ctx).is_err());

        let info = json!({"type": "camera", "camera_id": camera, "camera_name": "Entrée", "event": "motion"});
        assert_eq!(render_message("Mouvement : {camera}", &info), "Mouvement : Entrée");
        assert_eq!(render_message("{camera}", &json!({"type": "interval"})), "{camera}");
        assert_eq!(photo_camera(PhotoSource::Trigger, &info), Some(camera));
    }

    #[test]
    fn definition_serde_roundtrip() {
        let json = json!({
            "trigger": {"type": "measurement", "device_id": "0f8fad5b-d9cb-469f-a165-70867728950e", "kind": "temperature", "op": "<", "value": 17},
            "conditions": [{"type": "time_between", "start": "22:00", "end": "07:00"}],
            "actions": [{"type": "notify", "message": "Chambre froide"}]
        });
        let def: Definition = serde_json::from_value(json).unwrap();
        assert!(matches!(def.trigger, Trigger::Measurement { op: CompareOp::Lt, .. }));
        assert!(matches!(
            def.actions[0],
            Action::Notify {
                severity: Severity::Warning,
                ..
            }
        ));
    }

    #[test]
    fn validation_rejects_unknown_devices_and_bad_values() {
        let def = Definition {
            trigger: Trigger::Schedule {
                at: "25:00".into(),
                days: vec![8],
            },
            conditions: vec![Condition::Weather {
                field: "uv".into(),
                op: CompareOp::Gt,
                value: 1.0,
            }],
            actions: vec![Action::DeviceCommand {
                device_id: Uuid::new_v4(),
                command: ShutterCommand::Close.into(),
                value: None,
            }],
        };
        let errors = validate_definition(&def, &ValidationContext::default());
        assert!(errors.len() >= 4, "{errors:?}");
    }

    #[test]
    fn validation_checks_device_capabilities() {
        let shutter = Uuid::new_v4();
        let ctx = ctx_with(&[(
            shutter,
            "shutter",
            ShutterCapabilities {
                open: true,
                close: true,
                stop: true,
                position: false,
            },
        )]);
        let mk = |device_id, command: DeviceCommand, value| Definition {
            trigger: Trigger::Interval { minutes: 10 },
            conditions: vec![],
            actions: vec![Action::DeviceCommand {
                device_id,
                command,
                value,
            }],
        };
        assert!(validate_definition(&mk(shutter, ShutterCommand::Close.into(), None), &ctx).is_empty());
        assert!(!validate_definition(&mk(shutter, ShutterCommand::SetPosition.into(), Some(50.0)), &ctx).is_empty());

        let plug = Uuid::new_v4();
        let sensor = Uuid::new_v4();
        let ctx = ctx_with(&[
            (shutter, "shutter", ShutterCapabilities::default()),
            (plug, "switch", ShutterCapabilities::default()),
            (sensor, "sensor", ShutterCapabilities::default()),
        ]);
        assert!(validate_definition(&mk(plug, SwitchCommand::Toggle.into(), None), &ctx).is_empty());
        let mismatch = validate_definition(&mk(plug, ShutterCommand::Open.into(), None), &ctx);
        assert_eq!(mismatch[0].field, "definition.actions.0.command");
        let mismatch = validate_definition(&mk(shutter, SwitchCommand::On.into(), None), &ctx);
        assert_eq!(mismatch[0].field, "definition.actions.0.command");
        let not_commandable = validate_definition(&mk(sensor, SwitchCommand::On.into(), None), &ctx);
        assert_eq!(not_commandable[0].field, "definition.actions.0.device_id");

        let garage = Uuid::new_v4();
        let ctx = ctx_with(&[(garage, "garage_door", ShutterCapabilities::default())]);
        assert!(validate_definition(&mk(garage, ShutterCommand::Close.into(), None), &ctx).is_empty());
        for refused in [
            GateCommand::Pulse.into(),
            GateCommand::Pedestrian.into(),
            ShutterCommand::SetPosition.into(),
            SwitchCommand::On.into(),
        ] {
            let errors = validate_definition(&mk(garage, refused, None), &ctx);
            assert_eq!(errors[0].field, "definition.actions.0.command", "{refused:?}");
        }
    }

    #[test]
    fn delays_are_bounded() {
        let def = Definition {
            trigger: Trigger::Interval { minutes: 10 },
            conditions: vec![],
            actions: vec![Action::Delay { seconds: 3000 }, Action::Delay { seconds: 1000 }],
        };
        assert!(!validate_definition(&def, &ValidationContext::default()).is_empty());
    }

    fn away() -> Condition {
        Condition::HouseMode {
            modes: vec![HouseMode::Away],
        }
    }

    fn log(message: &str) -> Action {
        Action::LogEvent {
            message: message.into(),
        }
    }

    fn branch(then: Vec<Action>, otherwise: Vec<Action>) -> Action {
        Action::If {
            conditions: vec![away()],
            then,
            otherwise,
        }
    }

    fn fields(def: &Definition) -> Vec<String> {
        validate_definition(def, &ValidationContext::default())
            .into_iter()
            .map(|e| e.field)
            .collect()
    }

    #[test]
    fn branches_are_parsed_and_validated_recursively() {
        let def: Definition = serde_json::from_value(json!({
            "trigger": {"type": "interval", "minutes": 10},
            "actions": [
                {"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}],
                 "then": [{"type": "log_event", "message": "absents"}],
                 "else": [{"type": "log_event", "message": " "}, {"type": "notify", "message": "photo", "photo": {"from": "trigger"}}]},
                {"type": "log_event", "message": "suite"}
            ]
        }))
        .unwrap();
        assert_eq!(
            serde_json::to_value(&def).unwrap()["actions"][0]["else"][0]["type"],
            "log_event"
        );
        assert_eq!(
            fields(&def),
            [
                "definition.actions.0.else.0.message",
                "definition.actions.0.else.1.photo"
            ]
        );
        // Branche « sinon » facultative.
        let only_then: Definition = serde_json::from_value(json!({
            "trigger": {"type": "interval", "minutes": 10},
            "actions": [{"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}], "then": [{"type": "log_event", "message": "absents"}]}]
        }))
        .unwrap();
        assert!(fields(&only_then).is_empty());
    }

    #[test]
    fn branches_need_conditions_and_an_action() {
        let def = Definition {
            trigger: Trigger::Interval { minutes: 10 },
            conditions: vec![],
            actions: vec![Action::If {
                conditions: vec![Condition::HouseMode { modes: vec![] }],
                then: vec![],
                otherwise: vec![],
            }],
        };
        assert_eq!(
            fields(&def),
            ["definition.actions.0.conditions.0.modes", "definition.actions.0"]
        );
        let mut no_condition = def.clone();
        no_condition.actions = vec![Action::If {
            conditions: vec![],
            then: vec![log("ok")],
            otherwise: vec![],
        }];
        assert_eq!(fields(&no_condition), ["definition.actions.0.conditions"]);
    }

    #[test]
    fn branch_depth_size_and_delays_are_bounded() {
        let nested = |levels: usize| (0..levels).fold(log("fond"), |inner, _| branch(vec![inner], vec![]));
        let def = |actions| Definition {
            trigger: Trigger::Interval { minutes: 10 },
            conditions: vec![],
            actions,
        };
        assert!(fields(&def(vec![nested(MAX_BRANCH_DEPTH)])).is_empty());
        assert_eq!(
            fields(&def(vec![nested(MAX_BRANCH_DEPTH + 1)])),
            ["definition.actions.0.then.0.then.0.then.0"]
        );

        let many = |n| (0..n).map(|_| log("ok")).collect::<Vec<_>>();
        assert_eq!(
            fields(&def(vec![branch(many(11), vec![])])),
            ["definition.actions.0.then"]
        );
        let big = (0..4).map(|_| branch(many(10), vec![])).collect();
        assert_eq!(fields(&def(big)), ["definition.actions"]);

        // Délais : seule la branche la plus longue compte.
        let wait = |seconds| Action::Delay { seconds };
        assert!(fields(&def(vec![branch(vec![wait(3000)], vec![wait(3000)])])).is_empty());
        assert_eq!(
            fields(&def(vec![branch(vec![wait(3000)], vec![wait(10)]), wait(1000)])),
            ["definition.actions"]
        );
    }

    #[test]
    fn condition_evaluation() {
        let dev = Uuid::new_v4();
        let measurement =
            move |id: Uuid, kind: &str| (id == dev && kind == "temperature").then_some((16.0, Freshness::Fresh));
        let weather = |field: &str| (field == "temperature").then_some(31.0);
        let no_camera = |_: Uuid| None;
        let ctx = EvalContext {
            now: Utc::now(),
            local_time: NaiveTime::from_hms_opt(23, 30, 0).unwrap(),
            measurement: &measurement,
            weather: &weather,
            camera: &no_camera,
            house_mode: HouseMode::Home,
            daylight: None,
        };
        let c = Condition::Measurement {
            device_id: dev,
            kind: "temperature".into(),
            op: CompareOp::Lt,
            value: 17.0,
        };
        assert_eq!(eval_condition(&c, &ctx), Ok(true));
        let night = Condition::TimeBetween {
            start: "22:00".into(),
            end: "07:00".into(),
        };
        assert_eq!(eval_condition(&night, &ctx), Ok(true));
        let hot = Condition::Weather {
            field: "temperature".into(),
            op: CompareOp::Ge,
            value: 30.0,
        };
        assert_eq!(eval_condition(&hot, &ctx), Ok(true));
        let missing = Condition::Weather {
            field: "wind_speed".into(),
            op: CompareOp::Ge,
            value: 30.0,
        };
        assert!(eval_condition(&missing, &ctx).is_err());
        let unknown = Condition::Measurement {
            device_id: Uuid::new_v4(),
            kind: "temperature".into(),
            op: CompareOp::Lt,
            value: 1.0,
        };
        assert!(eval_condition(&unknown, &ctx).is_err());
    }

    #[test]
    fn house_mode_trigger_condition_and_action() {
        let def: Definition = serde_json::from_value(json!({
            "trigger": {"type": "house_mode", "mode": "away"},
            "conditions": [{"type": "house_mode", "modes": ["away", "vacation"]}],
            "actions": [{"type": "set_house_mode", "mode": "vacation"}]
        }))
        .unwrap();
        assert_eq!(
            def.trigger,
            Trigger::HouseMode {
                mode: Some(HouseMode::Away)
            }
        );
        assert!(validate_definition(&def, &ValidationContext::default()).is_empty());
        let any: Trigger = serde_json::from_value(json!({"type": "house_mode"})).unwrap();
        assert_eq!(any, Trigger::HouseMode { mode: None });

        let empty = Definition {
            conditions: vec![Condition::HouseMode { modes: vec![] }],
            ..def.clone()
        };
        assert_eq!(
            validate_definition(&empty, &ValidationContext::default())[0].field,
            "definition.conditions.0.modes"
        );

        let measurement = |_: Uuid, _: &str| None;
        let weather = |_: &str| None;
        let no_camera = |_: Uuid| None;
        let mut ctx = EvalContext {
            now: Utc::now(),
            local_time: NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
            measurement: &measurement,
            weather: &weather,
            camera: &no_camera,
            house_mode: HouseMode::Vacation,
            daylight: None,
        };
        assert_eq!(eval_condition(&def.conditions[0], &ctx), Ok(true));
        ctx.house_mode = HouseMode::Home;
        assert_eq!(eval_condition(&def.conditions[0], &ctx), Ok(false));
    }

    #[test]
    fn stale_measurements_are_not_used() {
        let dev = Uuid::new_v4();
        let measurement = move |_: Uuid, _: &str| Some((10.0, Freshness::Stale));
        let weather = |_: &str| None;
        let no_camera = |_: Uuid| None;
        let ctx = EvalContext {
            now: Utc::now(),
            local_time: NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
            measurement: &measurement,
            weather: &weather,
            camera: &no_camera,
            house_mode: HouseMode::Home,
            daylight: None,
        };
        let c = Condition::Measurement {
            device_id: dev,
            kind: "temperature".into(),
            op: CompareOp::Lt,
            value: 17.0,
        };
        assert!(eval_condition(&c, &ctx).is_err());
    }

    #[test]
    fn time_windows() {
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        assert!(time_between(t(8, 0), t(7, 0), t(9, 0)));
        assert!(!time_between(t(9, 0), t(7, 0), t(9, 0)));
        assert!(time_between(t(23, 0), t(22, 0), t(6, 0)));
        assert!(time_between(t(3, 0), t(22, 0), t(6, 0)));
        assert!(!time_between(t(12, 0), t(22, 0), t(6, 0)));
    }

    #[test]
    fn global_rate_limiter() {
        let mut l = RateLimiter::default();
        let t0 = Utc::now();
        assert!(l.allow(t0, 2));
        assert!(l.allow(t0, 2));
        assert!(!l.allow(t0 + chrono::Duration::seconds(10), 2));
        assert!(l.allow(t0 + chrono::Duration::seconds(61), 2));
    }

    #[test]
    fn automation_alerts_do_not_cascade() {
        let (handle, mut rx) = AutomationHandle::new();
        let mut alert = AlertRecord {
            id: Uuid::new_v4(),
            rule_id: None,
            dedup_key: "k".into(),
            kind: "temperature_low".into(),
            severity: "warning".into(),
            source: "automation:x".into(),
            device_id: None,
            camera_id: None,
            message: "m".into(),
            value: None,
            started_at: Utc::now(),
            last_seen_at: Utc::now(),
            resolved_at: None,
            acknowledged_at: None,
            acknowledged_by: None,
            notification_count: 0,
            last_notified_at: None,
        };
        handle.notify_alert(&alert);
        assert!(rx.try_recv().is_err());
        alert.source = "sensor".into();
        handle.notify_alert(&alert);
        assert!(rx.try_recv().is_ok());
    }

    const PARIS: sun::Location = sun::Location {
        latitude: 48.8566,
        longitude: 2.3522,
    };

    fn sun_rule(trigger: Value, conditions: Value) -> Definition {
        serde_json::from_value(json!({
            "trigger": trigger,
            "conditions": conditions,
            "actions": [{"type": "log_event", "message": "soleil"}]
        }))
        .unwrap()
    }

    #[test]
    fn sun_trigger_and_daylight_condition_need_the_house_location() {
        let def = sun_rule(
            json!({"type": "sun", "event": "sunset"}),
            json!([{"type": "daylight", "daylight": false}]),
        );
        assert_eq!(
            def.trigger,
            Trigger::Sun {
                event: SunEvent::Sunset,
                offset_minutes: 0,
                days: vec![]
            }
        );
        let fields: Vec<String> = validate_definition(&def, &ValidationContext::default())
            .into_iter()
            .map(|e| e.field)
            .collect();
        assert_eq!(fields, ["definition.trigger", "definition.conditions.0"]);
        let located = ValidationContext {
            location: Some(PARIS),
            ..ValidationContext::default()
        };
        assert!(validate_definition(&def, &located).is_empty());

        let bounds = sun_rule(
            json!({"type": "sun", "event": "sunrise", "offset_minutes": -181, "days": [0]}),
            json!([]),
        );
        let fields: Vec<String> = validate_definition(&bounds, &located)
            .into_iter()
            .map(|e| e.field)
            .collect();
        assert_eq!(fields, ["definition.trigger.offset_minutes", "definition.trigger.days"]);
    }

    #[test]
    fn sun_trigger_fires_once_in_its_window() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let at = sun::event_time(today, PARIS, SunEvent::Sunset, 30).unwrap();
        let due = |now| sun_trigger_due(today, now, PARIS, SunEvent::Sunset, 30);
        assert_eq!(due(at + chrono::Duration::seconds(10)), Some((today, at)));
        assert_eq!(due(at - chrono::Duration::seconds(10)), None);
        assert_eq!(due(at + chrono::Duration::seconds(95)), None);
    }

    #[test]
    fn sun_offset_can_move_the_trigger_to_the_next_day() {
        // Coucher vers 21 h 58 (heure d'été) + 3 h : déclenchement le lendemain
        // vers 0 h 58, rattaché au coucher de la veille.
        let evening = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        let at = sun::event_time(evening, PARIS, SunEvent::Sunset, 180).unwrap();
        let next_day = evening.succ_opt().unwrap();
        assert_eq!(
            sun_trigger_due(
                next_day,
                at + chrono::Duration::seconds(30),
                PARIS,
                SunEvent::Sunset,
                180
            ),
            Some((evening, at))
        );
    }

    #[test]
    fn daylight_condition() {
        let measurement = |_: Uuid, _: &str| None;
        let weather = |_: &str| None;
        let no_camera = |_: Uuid| None;
        let mut ctx = EvalContext {
            now: Utc::now(),
            local_time: NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
            measurement: &measurement,
            weather: &weather,
            camera: &no_camera,
            house_mode: HouseMode::Home,
            daylight: Some(false),
        };
        let night = Condition::Daylight { daylight: false };
        assert_eq!(eval_condition(&night, &ctx), Ok(true));
        assert_eq!(eval_condition(&Condition::Daylight { daylight: true }, &ctx), Ok(false));
        ctx.daylight = None;
        assert!(eval_condition(&night, &ctx).is_err());
    }
}
