//! Babyphone : surveillance de la chambre d'un enfant par une caméra.
//!
//! Le son de la caméra est écouté en continu ([`crate::cameras::sound`]) :
//! niveau affiché en direct et épisodes de bruit (pleurs) journalisés. Pendant
//! la surveillance (en permanence, sur une plage horaire ou après armement
//! manuel), un épisode, un mouvement de la caméra ou une température hors de
//! la plage choisie envoie une notification (photo jointe au besoin) et peut
//! lancer un enregistrement.
//!
//! Le module entier peut être masqué (`enabled`) : page, menu et blocs
//! disparaissent de l'interface et l'écoute est arrêtée. L'armement manuel est
//! persisté dans la table `settings` sous la clé `babyphone_state`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    alerts::{Notification, NotificationKind, dispatch},
    automation::parse_hhmm,
    cameras::{
        self, CameraRow, detection,
        onvif::Detection,
        recording,
        sound::{self, NoiseChange, NoiseRule, NoiseTracker, SoundEvent},
    },
    devices,
    error::{AppError, AppResult, FieldError, Validator},
    events::{Category, EventRecord, NewEvent, Severity},
    settings::MAX_RECORDING_SECONDS,
    state::AppState,
};

/// Source des événements du babyphone dans le journal.
pub const SOURCE: &str = "babyphone";
const STATE_KEY: &str = "babyphone_state";
/// Écart (°C ou %) à franchir pour quitter un état « trop chaud / trop froid ».
const HYSTERESIS: f64 = 0.3;
/// Âge maximal d'une mesure de température prise en compte.
const READING_MAX_AGE_MINUTES: i64 = 30;
/// Intervalle de la surveillance (caméra modifiée, température).
const TICK: Duration = Duration::from_secs(15);

/// Quand les alertes sont envoyées.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MonitoringMode {
    Always,
    /// Plage horaire quotidienne (heure locale).
    #[default]
    Schedule,
    /// Armement depuis la page du babyphone.
    Manual,
}

/// Flux écouté.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SoundStream {
    Main,
    /// Flux secondaire s'il existe (moins coûteux à relayer).
    #[default]
    Sub,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BabyphoneSettings {
    /// Module affiché ; masqué : absent de l'interface, écoute arrêtée.
    pub enabled: bool,
    pub name: String,
    pub camera_id: Option<Uuid>,
    /// Préfixe MQTT de la caméra si c'est une Shelly (`topic_prefix`) : vision
    /// de nuit et sensibilité du mouvement réglées en RPC ([`cameras::shelly`]).
    pub camera_mqtt_prefix: Option<String>,
    /// Image du flux secondaire sur la page (moins de données, moins nette).
    pub use_substream: bool,
    /// Capteur de température et d'humidité de la chambre.
    pub sensor_device_id: Option<Uuid>,
    pub temperature_min: f64,
    pub temperature_max: f64,
    pub humidity_min: f64,
    pub humidity_max: f64,
    pub sound_detection: bool,
    pub sound_stream: SoundStream,
    /// Niveau (dBFS) à partir duquel le son est considéré comme du bruit.
    pub sound_threshold_db: f64,
    /// Durée de bruit (courtes pauses comprises) avant le signalement.
    pub sound_trigger_seconds: u32,
    /// Durée de calme qui clôt un épisode.
    pub sound_calm_seconds: u32,
    /// Alerte sur les mouvements signalés par la caméra (ONVIF ou analyse de l'image).
    pub motion_alerts: bool,
    pub temperature_alerts: bool,
    pub monitoring: MonitoringMode,
    /// Plage de surveillance (« HH:MM », heure locale), qui peut passer minuit.
    pub schedule_start: String,
    pub schedule_end: String,
    /// Notifications (interface, Web Push, push) pendant la surveillance.
    pub notifications: bool,
    pub notification_severity: Severity,
    pub notification_photo: bool,
    /// Délai minimal entre deux notifications de même nature (0 : aucun).
    pub notification_interval_minutes: u32,
    /// Enregistrement vidéo lors d'un épisode de bruit pendant la surveillance.
    pub record_on_sound: bool,
    pub record_seconds: u32,
}

impl Default for BabyphoneSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            name: "Babyphone".into(),
            camera_id: None,
            camera_mqtt_prefix: None,
            use_substream: false,
            sensor_device_id: None,
            temperature_min: 18.0,
            temperature_max: 21.0,
            humidity_min: 40.0,
            humidity_max: 60.0,
            sound_detection: true,
            sound_stream: SoundStream::Sub,
            sound_threshold_db: -40.0,
            sound_trigger_seconds: 3,
            sound_calm_seconds: 30,
            motion_alerts: false,
            temperature_alerts: true,
            monitoring: MonitoringMode::Schedule,
            schedule_start: "19:30".into(),
            schedule_end: "07:30".into(),
            notifications: true,
            notification_severity: Severity::Warning,
            notification_photo: true,
            notification_interval_minutes: 5,
            record_on_sound: false,
            record_seconds: 60,
        }
    }
}

impl BabyphoneSettings {
    /// Préfixe MQTT de la caméra Shelly, s'il est renseigné.
    pub fn camera_prefix(&self) -> Option<&str> {
        self.camera_mqtt_prefix.as_deref().filter(|p| !p.is_empty())
    }

    fn noise_rule(&self) -> NoiseRule {
        NoiseRule {
            threshold_db: self.sound_threshold_db,
            trigger_seconds: self.sound_trigger_seconds,
            calm_seconds: self.sound_calm_seconds,
        }
    }

    /// Caméra écoutée (module affiché et écoute activée).
    fn listened_camera(&self) -> Option<Uuid> {
        self.camera_id.filter(|_| self.enabled && self.sound_detection)
    }
}

pub fn validate_settings(s: &BabyphoneSettings) -> Vec<FieldError> {
    let mut v = Validator::new();
    v.name("name", &s.name, 40);
    if let Some(Err(e)) = s.camera_prefix().map(crate::mqtt::rpc::validate_prefix) {
        v.add("camera_mqtt_prefix", e);
    }
    v.check(
        s.temperature_min.is_finite() && (5.0..=35.0).contains(&s.temperature_min),
        "temperature_min",
        "entre 5 et 35 °C",
    );
    v.check(
        s.temperature_max.is_finite() && s.temperature_max > s.temperature_min && s.temperature_max <= 35.0,
        "temperature_max",
        "supérieure au minimum, 35 °C au plus",
    );
    v.check(
        s.humidity_min.is_finite() && (0.0..=100.0).contains(&s.humidity_min),
        "humidity_min",
        "entre 0 et 100 %",
    );
    v.check(
        s.humidity_max.is_finite() && s.humidity_max > s.humidity_min && s.humidity_max <= 100.0,
        "humidity_max",
        "supérieure au minimum, 100 % au plus",
    );
    v.check(
        s.sound_threshold_db.is_finite() && (-90.0..=-5.0).contains(&s.sound_threshold_db),
        "sound_threshold_db",
        "entre -90 et -5 dB",
    );
    v.check(
        (1..=60).contains(&s.sound_trigger_seconds),
        "sound_trigger_seconds",
        "entre 1 et 60 secondes",
    );
    v.check(
        (5..=600).contains(&s.sound_calm_seconds),
        "sound_calm_seconds",
        "entre 5 et 600 secondes",
    );
    let start = parse_hhmm(&s.schedule_start);
    let end = parse_hhmm(&s.schedule_end);
    v.check(start.is_some(), "schedule_start", "heure au format HH:MM attendue");
    v.check(end.is_some(), "schedule_end", "heure au format HH:MM attendue");
    v.check(
        start.is_none() || end.is_none() || start != end,
        "schedule_end",
        "la fin doit différer du début",
    );
    v.check(
        s.notification_severity != Severity::Debug,
        "notification_severity",
        "niveau trop bas",
    );
    v.check(
        s.notification_interval_minutes <= 120,
        "notification_interval_minutes",
        "entre 0 et 120 minutes",
    );
    v.check(
        (10..=MAX_RECORDING_SECONDS).contains(&s.record_seconds),
        "record_seconds",
        format!("entre 10 et {MAX_RECORDING_SECONDS} secondes"),
    );
    v.into_errors()
}

/// Vérifie que la caméra et le capteur choisis existent.
pub async fn check_references(app: &AppState, s: &BabyphoneSettings) -> AppResult<()> {
    if let Some(id) = s.camera_id {
        if cameras::get_camera(&app.db, id).await?.is_none() {
            return Err(AppError::field("camera_id", "caméra introuvable"));
        }
    }
    if let Some(id) = s.sensor_device_id {
        if devices::get_device(&app.db, id).await?.is_none() {
            return Err(AppError::field("sensor_device_id", "capteur introuvable"));
        }
    }
    Ok(())
}

/// Heure dans la plage `[start, end[`, qui peut passer minuit.
pub fn in_window(now: NaiveTime, start: NaiveTime, end: NaiveTime) -> bool {
    if start <= end {
        start <= now && now < end
    } else {
        now >= start || now < end
    }
}

/// Surveillance active : les alertes sont envoyées.
pub fn monitoring_active(s: &BabyphoneSettings, armed: bool, local: NaiveTime) -> bool {
    s.enabled
        && match s.monitoring {
            MonitoringMode::Always => true,
            MonitoringMode::Manual => armed,
            MonitoringMode::Schedule => match (parse_hhmm(&s.schedule_start), parse_hhmm(&s.schedule_end)) {
                (Some(start), Some(end)) => in_window(local, start, end),
                _ => false,
            },
        }
}

/// Position d'une mesure par rapport à sa plage.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    #[default]
    Ok,
    Low,
    High,
}

/// Nouvelle position d'une mesure : une sortie de plage n'est levée qu'une
/// fois la mesure revenue de [`HYSTERESIS`] dans la plage.
pub fn zone_of(previous: Zone, value: f64, min: f64, max: f64) -> Zone {
    match previous {
        Zone::Low if value < min + HYSTERESIS => Zone::Low,
        Zone::High if value > max - HYSTERESIS => Zone::High,
        _ if value < min => Zone::Low,
        _ if value > max => Zone::High,
        _ => Zone::Ok,
    }
}

/// Armement manuel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArmState {
    pub armed: bool,
    pub since: DateTime<Utc>,
    /// Auteur du dernier changement (`user:…`).
    pub changed_by: String,
}

impl Default for ArmState {
    fn default() -> Self {
        Self {
            armed: false,
            since: Utc::now(),
            changed_by: "system".into(),
        }
    }
}

/// Écoute du son, en direct.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SoundStatus {
    pub listening: bool,
    /// Niveau le plus fort de la dernière seconde (dBFS).
    pub level_db: Option<f64>,
    /// Épisode de bruit en cours.
    pub noise: bool,
    pub noise_since: Option<DateTime<Utc>>,
    pub last_noise_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AlertKind {
    Sound,
    Motion,
    Temperature,
    Humidity,
}

pub struct BabyphoneService {
    arm: RwLock<ArmState>,
    sound: RwLock<SoundStatus>,
    /// Dernière notification envoyée, par nature (limitation).
    notified: Mutex<HashMap<AlertKind, Instant>>,
    /// Position des mesures de la chambre (température, humidité).
    zones: Mutex<(Zone, Zone)>,
}

impl BabyphoneService {
    pub async fn load(db: &PgPool) -> Result<Self, sqlx::Error> {
        let stored: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = $1")
            .bind(STATE_KEY)
            .fetch_optional(db)
            .await?;
        let arm = match stored.map(serde_json::from_value::<ArmState>) {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                tracing::warn!(erreur = %e, "armement du babyphone illisible, babyphone désarmé");
                ArmState::default()
            }
            None => ArmState::default(),
        };
        Ok(Self {
            arm: RwLock::new(arm),
            sound: RwLock::new(SoundStatus::default()),
            notified: Mutex::new(HashMap::new()),
            zones: Mutex::new((Zone::Ok, Zone::Ok)),
        })
    }

    pub fn arm_state(&self) -> ArmState {
        self.arm.read().expect("verrou babyphone").clone()
    }

    pub fn sound(&self) -> SoundStatus {
        self.sound.read().expect("verrou babyphone").clone()
    }

    fn update_sound<R>(&self, f: impl FnOnce(&mut SoundStatus) -> R) -> R {
        f(&mut self.sound.write().expect("verrou babyphone"))
    }
}

/// État du babyphone renvoyé par l'API et publié en temps réel.
#[derive(Debug, Clone, Serialize)]
pub struct BabyphoneStatus {
    pub enabled: bool,
    pub arm: ArmState,
    pub monitoring_active: bool,
    pub sound: SoundStatus,
    pub temperature_zone: Zone,
    pub humidity_zone: Zone,
}

fn local_time(app: &AppState) -> NaiveTime {
    let tz: chrono_tz::Tz = app
        .settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris);
    Utc::now().with_timezone(&tz).time()
}

pub fn status(app: &AppState) -> BabyphoneStatus {
    let s = app.settings.get().babyphone;
    let arm = app.babyphone.arm_state();
    let (temperature_zone, humidity_zone) = *app.babyphone.zones.lock().expect("verrou babyphone");
    BabyphoneStatus {
        enabled: s.enabled,
        monitoring_active: monitoring_active(&s, arm.armed, local_time(app)),
        arm,
        sound: app.babyphone.sound(),
        temperature_zone,
        humidity_zone,
    }
}

fn publish_status(app: &AppState) {
    app.hub.publish("babyphone", &status(app));
}

/// Arme ou désarme la surveillance manuelle.
pub async fn set_armed(app: &AppState, armed: bool, source: &str) -> AppResult<BabyphoneStatus> {
    if !app.settings.get().babyphone.enabled {
        return Err(AppError::Conflict(
            "babyphone masqué (Configuration › Babyphone)".into(),
        ));
    }
    if app.babyphone.arm_state().armed != armed {
        let next = ArmState {
            armed,
            since: Utc::now(),
            changed_by: source.to_string(),
        };
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        )
        .bind(STATE_KEY)
        .bind(serde_json::to_value(&next).map_err(anyhow::Error::from)?)
        .execute(&app.db)
        .await?;
        *app.babyphone.arm.write().expect("verrou babyphone") = next;
        let name = app.settings.get().babyphone.name;
        app.events.emit(NewEvent::new(
            Category::System,
            Severity::Info,
            SOURCE,
            if armed {
                format!("{name} : surveillance armée")
            } else {
                format!("{name} : surveillance désarmée")
            },
        ));
        publish_status(app);
    }
    Ok(status(app))
}

/// Événements du babyphone depuis `since`, du plus récent au plus ancien.
pub async fn journal(db: &PgPool, since: DateTime<Utc>) -> Result<Vec<EventRecord>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, ts, category, severity, source, device_id, camera_id, message, details
         FROM events WHERE source = $1 AND ts >= $2 ORDER BY ts DESC, id DESC LIMIT 200",
    )
    .bind(SOURCE)
    .bind(since)
    .fetch_all(db)
    .await
}

/// Photo de la caméra : service ONVIF ou analyse de l'image, sinon image
/// prise sur le flux.
async fn photo(app: &AppState, cam: &CameraRow) -> Result<Vec<u8>, String> {
    if cam.onvif_enabled || cam.motion_detection {
        if let Ok(bytes) = detection::snapshot(app, cam.id).await {
            return Ok(bytes);
        }
    }
    cameras::motion::grab_jpeg(app, cam).await
}

/// Notification pendant la surveillance, au plus une par nature et par délai choisi.
fn alert(app: &AppState, kind: AlertKind, message: String, camera: Option<CameraRow>) {
    let s = app.settings.get().babyphone;
    if !s.notifications || !monitoring_active(&s, app.babyphone.arm_state().armed, local_time(app)) {
        return;
    }
    {
        let mut notified = app.babyphone.notified.lock().expect("verrou babyphone");
        let interval = Duration::from_secs(u64::from(s.notification_interval_minutes) * 60);
        if notified.get(&kind).is_some_and(|at| at.elapsed() < interval) {
            return;
        }
        notified.insert(kind, Instant::now());
    }
    let app = app.clone();
    tokio::spawn(async move {
        let image: Option<Arc<[u8]>> = match camera.filter(|_| s.notification_photo) {
            Some(cam) => match photo(&app, &cam).await {
                Ok(bytes) => Some(bytes.into()),
                Err(e) => {
                    tracing::debug!(erreur = %e, "photo du babyphone indisponible");
                    None
                }
            },
            None => None,
        };
        dispatch(
            &app,
            Notification {
                kind: NotificationKind::Automation,
                title: s.name,
                message,
                severity: s.notification_severity,
                alert_id: None,
                ts: Utc::now(),
                image,
            },
        );
    });
}

fn noise_started(app: &AppState, cam: &CameraRow, at: DateTime<Utc>, level: f64) {
    let s = app.settings.get().babyphone;
    app.babyphone.update_sound(|st| {
        st.noise = true;
        st.noise_since = Some(at);
        st.last_noise_at = Some(Utc::now());
    });
    publish_status(app);
    app.events.emit(
        NewEvent::new(
            Category::Camera,
            Severity::Info,
            SOURCE,
            format!("{} : pleurs ou bruit détectés", s.name),
        )
        .camera(cam.id)
        .details(json!({ "kind": "sound", "level_db": level.round() })),
    );
    let active = monitoring_active(&s, app.babyphone.arm_state().armed, local_time(app));
    alert(
        app,
        AlertKind::Sound,
        "Pleurs ou bruit dans la chambre".into(),
        Some(cam.clone()),
    );
    if active && s.record_on_sound {
        let app = app.clone();
        let id = cam.id;
        tokio::spawn(async move {
            if let Err(e) = recording::start(
                &app,
                id,
                Some(s.record_seconds),
                &format!("{} : pleurs ou bruit", s.name),
                SOURCE,
            )
            .await
            {
                tracing::warn!(erreur = %e, "enregistrement du babyphone impossible");
            }
        });
    }
}

fn noise_ended(app: &AppState, cam: &CameraRow, started_at: DateTime<Utc>, seconds: u32, peak_db: f64) {
    let name = app.settings.get().babyphone.name;
    app.babyphone.update_sound(|st| {
        st.noise = false;
        st.noise_since = None;
    });
    publish_status(app);
    app.events.emit(
        NewEvent::new(
            Category::Camera,
            Severity::Info,
            SOURCE,
            format!("{name} : calme revenu après {}", format_duration(seconds)),
        )
        .camera(cam.id)
        .details(json!({
            "kind": "sound_end",
            "started_at": started_at,
            "seconds": seconds,
            "peak_db": peak_db.round(),
        })),
    );
}

pub fn format_duration(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// Mouvement signalé par la caméra du babyphone ([`detection::detection_started`]).
pub fn camera_detection(app: &AppState, cam: &CameraRow, kind: Detection) {
    let s = app.settings.get().babyphone;
    if !s.enabled || !s.motion_alerts || s.camera_id != Some(cam.id) {
        return;
    }
    let what = match kind {
        Detection::Motion => "mouvement",
        Detection::Person => "personne",
    };
    app.events.emit(
        NewEvent::new(
            Category::Camera,
            Severity::Info,
            SOURCE,
            format!("{} : {what} détecté(e)", s.name),
        )
        .camera(cam.id)
        .details(json!({ "kind": "motion", "detection": kind })),
    );
    alert(
        app,
        AlertKind::Motion,
        format!("Mouvement dans la chambre ({what})"),
        Some(cam.clone()),
    );
}

/// Température et humidité de la chambre comparées à leurs plages.
fn check_room(app: &AppState, s: &BabyphoneSettings) {
    let Some(device) = s.sensor_device_id.filter(|_| s.enabled) else {
        *app.babyphone.zones.lock().expect("verrou babyphone") = (Zone::Ok, Zone::Ok);
        return;
    };
    let now = Utc::now();
    let fresh = |kind: &str| {
        app.sensors
            .current(device, kind)
            .filter(|r| (now - r.ts).num_minutes() <= READING_MAX_AGE_MINUTES)
            .map(|r| r.value)
    };
    let (prev_t, prev_h) = *app.babyphone.zones.lock().expect("verrou babyphone");
    let temperature = fresh("temperature").map(|v| (v, zone_of(prev_t, v, s.temperature_min, s.temperature_max)));
    let humidity = fresh("humidity").map(|v| (v, zone_of(prev_h, v, s.humidity_min, s.humidity_max)));
    let next = (
        temperature.map_or(prev_t, |(_, z)| z),
        humidity.map_or(prev_h, |(_, z)| z),
    );
    *app.babyphone.zones.lock().expect("verrou babyphone") = next;
    if next == (prev_t, prev_h) {
        return;
    }
    publish_status(app);
    let checks = [
        (
            temperature,
            prev_t,
            AlertKind::Temperature,
            "temperature",
            "Température",
            "°C",
            s.temperature_min,
            s.temperature_max,
        ),
        (
            humidity,
            prev_h,
            AlertKind::Humidity,
            "humidity",
            "Humidité",
            "%",
            s.humidity_min,
            s.humidity_max,
        ),
    ];
    for (reading, previous, kind, key, label, unit, min, max) in checks {
        let Some((value, zone)) = reading else { continue };
        if zone == previous {
            continue;
        }
        let value = format!("{} {unit}", decimal(value, 1));
        let message = match zone {
            Zone::Low => format!(
                "{label} trop basse dans la chambre : {value} (minimum {} {unit})",
                decimal(min, 1)
            ),
            Zone::High => format!(
                "{label} trop haute dans la chambre : {value} (maximum {} {unit})",
                decimal(max, 1)
            ),
            Zone::Ok => format!("{label} de nouveau dans la plage : {value}"),
        };
        app.events.emit(
            NewEvent::new(
                Category::Sensor,
                if zone == Zone::Ok {
                    Severity::Info
                } else {
                    Severity::Warning
                },
                SOURCE,
                format!("{} : {message}", s.name),
            )
            .device(device)
            .details(json!({ "kind": key, "zone": zone })),
        );
        if zone != Zone::Ok && s.temperature_alerts {
            alert(app, kind, message, None);
        }
    }
}

/// Nombre à la française, sans décimale inutile (« 18 », « 17,5 »).
fn decimal(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    text.replace('.', ",")
}

fn reset_sound(app: &AppState) {
    app.babyphone.update_sound(|st| *st = SoundStatus::default());
    publish_status(app);
}

/// Écoute de la caméra, relancée après un échec (10 s à 5 min).
async fn listen(app: AppState, cam: CameraRow, prefer_substream: bool, token: CancellationToken) {
    let mut failures: u32 = 0;
    let mut settings_rx = app.settings.subscribe();
    let mut settings = app.settings.get().babyphone;
    loop {
        let mut tracker = NoiseTracker::default();
        let mut second: Vec<f64> = Vec::with_capacity(4);
        let result = sound::listen(
            &app,
            &cam,
            prefer_substream,
            &token,
            &mut failures,
            |event| match event {
                SoundEvent::Listening => {
                    app.babyphone.update_sound(|st| {
                        st.listening = true;
                        st.error = None;
                    });
                    publish_status(&app);
                }
                SoundEvent::Level(level) => {
                    if settings_rx.has_changed().unwrap_or(false) {
                        settings_rx.mark_unchanged();
                        settings = app.settings.get().babyphone;
                    }
                    let now = Utc::now();
                    match tracker.update(level, &settings.noise_rule(), now) {
                        Some(NoiseChange::Started { at }) => noise_started(&app, &cam, at, level),
                        Some(NoiseChange::Ended {
                            started_at,
                            seconds,
                            peak_db,
                        }) => noise_ended(&app, &cam, started_at, seconds, peak_db),
                        None => {}
                    }
                    if tracker.active && level >= settings.sound_threshold_db {
                        app.babyphone.update_sound(|st| st.last_noise_at = Some(now));
                    }
                    second.push(level);
                    if second.len() * sound::BLOCK_MS as usize >= 1000 {
                        let peak = second.drain(..).fold(sound::SILENCE_DB, f64::max);
                        let snapshot = app.babyphone.update_sound(|st| {
                            st.level_db = Some((peak * 10.0).round() / 10.0);
                            st.clone()
                        });
                        app.hub.publish("babyphone_sound", &snapshot);
                    }
                }
            },
        )
        .await;
        // Épisode en cours interrompu : l'état est remis à zéro ci-dessous ou
        // par le superviseur, sans journaliser un faux retour au calme.
        let error = match result {
            Ok(()) => return,
            Err(e) => e,
        };
        if token.is_cancelled() {
            return;
        }
        failures += 1;
        let first = app.babyphone.update_sound(|st| {
            let first = st.error.is_none();
            *st = SoundStatus {
                error: Some(error.clone()),
                last_noise_at: st.last_noise_at,
                ..SoundStatus::default()
            };
            first
        });
        publish_status(&app);
        if first {
            app.events.emit(
                NewEvent::new(
                    Category::Camera,
                    Severity::Warning,
                    SOURCE,
                    format!("{} : écoute de « {} » indisponible : {error}", settings.name, cam.name),
                )
                .camera(cam.id),
            );
        }
        let delay = Duration::from_secs((10u64 << (failures - 1).min(5)).min(300));
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = token.cancelled() => return,
        }
    }
}

/// Superviseur : écoute de la caméra choisie (relancée quand elle ou les
/// réglages changent) et surveillance de la température de la chambre.
pub async fn run_babyphone(app: AppState, shutdown: CancellationToken) {
    let mut settings_rx = app.settings.subscribe();
    let mut listener: Option<(String, CancellationToken)> = None;
    loop {
        let s = app.settings.get().babyphone;
        let wanted = match s.listened_camera() {
            Some(id) => cameras::get_camera(&app.db, id)
                .await
                .map(|cam| cam.filter(|c| c.enabled)),
            None => Ok(None),
        };
        match wanted {
            // Écoute en cours conservée.
            Err(e) => tracing::warn!(
                erreur = %crate::storage::describe_db_error(&e),
                "lecture de la caméra du babyphone impossible"
            ),
            Ok(wanted) => {
                let print = wanted
                    .as_ref()
                    .map(|c| format!("{}|{:?}|{}", c.id, s.sound_stream, c.updated_at.timestamp_micros()));
                if listener.as_ref().map(|(p, _)| p) != print.as_ref() {
                    if let Some((_, token)) = listener.take() {
                        token.cancel();
                        reset_sound(&app);
                    }
                    if let (Some(cam), Some(print)) = (wanted, print) {
                        let token = shutdown.child_token();
                        listener = Some((print, token.clone()));
                        tokio::spawn(listen(app.clone(), cam, s.sound_stream == SoundStream::Sub, token));
                    }
                }
            }
        }
        check_room(&app, &s);
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            changed = settings_rx.changed() => if changed.is_err() { return },
            _ = shutdown.cancelled() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hm(s: &str) -> NaiveTime {
        parse_hhmm(s).unwrap()
    }

    #[test]
    fn defaults_are_valid_and_hidden() {
        let s = BabyphoneSettings::default();
        assert!(validate_settings(&s).is_empty());
        assert!(!s.enabled, "module masqué par défaut");
        assert_eq!(s.listened_camera(), None);
    }

    #[test]
    fn invalid_settings_are_reported_per_field() {
        let s = BabyphoneSettings {
            name: " ".into(),
            temperature_max: 10.0,
            sound_threshold_db: 3.0,
            sound_trigger_seconds: 0,
            schedule_start: "7h".into(),
            record_seconds: 5,
            notification_severity: Severity::Debug,
            ..BabyphoneSettings::default()
        };
        let fields: Vec<String> = validate_settings(&s).into_iter().map(|f| f.field).collect();
        for field in [
            "name",
            "temperature_max",
            "sound_threshold_db",
            "sound_trigger_seconds",
            "schedule_start",
            "record_seconds",
            "notification_severity",
        ] {
            assert!(fields.iter().any(|f| f == field), "{field} absent de {fields:?}");
        }
        let empty = BabyphoneSettings {
            schedule_end: "19:30".into(),
            ..BabyphoneSettings::default()
        };
        assert!(!validate_settings(&empty).is_empty(), "plage vide");
    }

    #[test]
    fn schedule_can_span_midnight() {
        assert!(in_window(hm("22:00"), hm("19:30"), hm("07:30")));
        assert!(in_window(hm("03:00"), hm("19:30"), hm("07:30")));
        assert!(!in_window(hm("07:30"), hm("19:30"), hm("07:30")));
        assert!(!in_window(hm("12:00"), hm("19:30"), hm("07:30")));
        assert!(in_window(hm("14:00"), hm("13:00"), hm("15:30")));
        assert!(!in_window(hm("16:00"), hm("13:00"), hm("15:30")));
    }

    #[test]
    fn monitoring_follows_mode_and_visibility() {
        let mut s = BabyphoneSettings {
            enabled: true,
            ..BabyphoneSettings::default()
        };
        assert!(monitoring_active(&s, false, hm("23:00")));
        assert!(!monitoring_active(&s, true, hm("12:00")), "hors plage, même armé");
        s.monitoring = MonitoringMode::Manual;
        assert!(!monitoring_active(&s, false, hm("23:00")));
        assert!(monitoring_active(&s, true, hm("12:00")));
        s.monitoring = MonitoringMode::Always;
        assert!(monitoring_active(&s, false, hm("12:00")));
        s.enabled = false;
        assert!(!monitoring_active(&s, true, hm("23:00")), "module masqué");
    }

    #[test]
    fn listening_requires_visible_module_and_sound_detection() {
        let id = Uuid::new_v4();
        let mut s = BabyphoneSettings {
            camera_id: Some(id),
            ..BabyphoneSettings::default()
        };
        assert_eq!(s.listened_camera(), None);
        s.enabled = true;
        assert_eq!(s.listened_camera(), Some(id));
        s.sound_detection = false;
        assert_eq!(s.listened_camera(), None);
    }

    #[test]
    fn zones_use_hysteresis() {
        let (min, max) = (18.0, 21.0);
        assert_eq!(zone_of(Zone::Ok, 19.0, min, max), Zone::Ok);
        assert_eq!(zone_of(Zone::Ok, 17.9, min, max), Zone::Low);
        // Juste revenue dans la plage : toujours trop froid.
        assert_eq!(zone_of(Zone::Low, 18.1, min, max), Zone::Low);
        assert_eq!(zone_of(Zone::Low, 18.3, min, max), Zone::Ok);
        assert_eq!(zone_of(Zone::Ok, 21.2, min, max), Zone::High);
        assert_eq!(zone_of(Zone::High, 20.8, min, max), Zone::High);
        assert_eq!(zone_of(Zone::High, 20.6, min, max), Zone::Ok);
        // Passage direct d'un extrême à l'autre.
        assert_eq!(zone_of(Zone::Low, 25.0, min, max), Zone::High);
    }

    #[test]
    fn durations_and_values_are_readable() {
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(120), "2 min");
        assert_eq!(format_duration(95), "1 min 35 s");
        assert_eq!(decimal(18.0, 1), "18");
        assert_eq!(decimal(17.46, 1), "17,5");
        assert_eq!(decimal(60.0, 0), "60");
    }

    #[test]
    fn arm_state_round_trips() {
        let state = ArmState {
            armed: true,
            since: "2026-11-01T20:00:00Z".parse().unwrap(),
            changed_by: "user:nico".into(),
        };
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(value["armed"], json!(true));
        assert_eq!(serde_json::from_value::<ArmState>(value).unwrap(), state);
    }
}
