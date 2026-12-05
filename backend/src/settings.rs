//! Paramètres applicatifs persistés en base (table `settings`, une ligne par
//! section). Les valeurs sont gardées en cache mémoire et chaque modification
//! incrémente un compteur observable (`watch`) pour que les services concernés
//! (MQTT, météo...) se reconfigurent.

use std::{str::FromStr, sync::RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::watch;

use crate::{
    config::AppConfig,
    energy::EnergySettings,
    error::{AppError, AppResult, Validator},
    events::Severity,
    mqtt::topic::validate_filter,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralSettings {
    pub theme: ThemePreference,
    pub temperature_unit: TemperatureUnit,
    pub timezone: String,
    pub dashboard_camera_previews: u8,
    pub show_humidity: bool,
    /// Capteur affiché comme « température extérieure » sur la vue d'ensemble.
    pub outdoor_device_id: Option<uuid::Uuid>,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            temperature_unit: TemperatureUnit::Celsius,
            timezone: "Europe/Paris".into(),
            dashboard_camera_previews: 2,
            show_humidity: true,
            outdoor_device_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WeatherSettings {
    pub enabled: bool,
    pub provider: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub location_name: Option<String>,
    pub refresh_minutes: u32,
}

impl Default for WeatherSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "open-meteo".into(),
            latitude: None,
            longitude: None,
            location_name: None,
            refresh_minutes: 15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RetentionSettings {
    pub raw_measurements_days: u32,
    pub hourly_measurements_days: u32,
    pub events_days: u32,
    pub alerts_days: u32,
    pub commands_days: u32,
    pub automation_runs_days: u32,
    /// Positions des téléphones suivis (données personnelles).
    pub location_points_days: u32,
}

impl Default for RetentionSettings {
    fn default() -> Self {
        Self {
            raw_measurements_days: 90,
            hourly_measurements_days: 1095,
            events_days: 90,
            alerts_days: 365,
            commands_days: 180,
            automation_runs_days: 90,
            location_points_days: 90,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CameraDisplaySettings {
    /// `auto`, ou nombre de colonnes (`1` à `4`).
    pub layout: String,
    pub max_simultaneous_streams: u8,
    /// Enregistrement sur événement (scénarios, bouton « Enregistrer »).
    pub recording_enabled: bool,
    /// Durée de conservation des vidéos par la passerelle.
    pub recording_retention_days: u32,
    /// Durée d'un enregistrement lancé sans durée explicite.
    pub recording_default_seconds: u32,
    /// Secondes conservées avant chaque événement (0 : pas de
    /// pré-enregistrement ; sinon la caméra reste connectée en permanence).
    pub pre_record_seconds: u32,
    /// Vignette jointe à chaque détection de la chronologie.
    pub detection_snapshots: bool,
}

impl Default for CameraDisplaySettings {
    fn default() -> Self {
        Self {
            layout: "auto".into(),
            max_simultaneous_streams: 4,
            recording_enabled: false,
            recording_retention_days: 7,
            recording_default_seconds: 60,
            pre_record_seconds: 0,
            detection_snapshots: true,
        }
    }
}

/// Durée maximale d'un enregistrement (prolongations comprises).
pub const MAX_RECORDING_SECONDS: u32 = 1800;
/// Durée maximale du pré-enregistrement.
pub const MAX_PRE_RECORD_SECONDS: u32 = 60;

/// Broker auquel le tableau de bord se connecte.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MqttMode {
    /// Broker existant du réseau local (`host`, `port`, `username`).
    #[default]
    External,
    /// Broker intégré (service `mosquitto`), sans broker existant.
    Internal,
    /// Broker intégré relié au broker existant par un pont : les topics des
    /// deux brokers sont échangés dans les deux sens.
    Mixed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MqttSettings {
    pub mode: MqttMode,
    pub enabled: bool,
    /// Broker existant (modes externe et mixte).
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub client_id: String,
    pub keep_alive_seconds: u16,
    pub reconnect_min_seconds: u32,
    pub reconnect_max_seconds: u32,
    /// Filtres souscrits uniquement pour la page de diagnostic.
    pub discovery_filters: Vec<String>,
    /// Découverte des capteurs : annonces Home Assistant et Shelly Gen1
    /// souscrites en permanence ([`crate::mqtt::discovery`]).
    pub auto_discovery: bool,
    /// Préfixe des annonces Home Assistant (`homeassistant` par défaut).
    pub ha_discovery_prefix: String,
    /// Journalise chaque mesure reçue (désactivé : l'historique fait foi).
    pub log_measurement_events: bool,
}

impl Default for MqttSettings {
    fn default() -> Self {
        Self {
            mode: MqttMode::External,
            enabled: true,
            host: String::new(),
            port: 1883,
            username: None,
            client_id: "smart-home-dashboard".into(),
            keep_alive_seconds: 30,
            reconnect_min_seconds: 1,
            reconnect_max_seconds: 60,
            discovery_filters: Vec::new(),
            auto_discovery: true,
            ha_discovery_prefix: "homeassistant".into(),
            log_measurement_events: false,
        }
    }
}

impl MqttSettings {
    pub fn from_env(env: &AppConfig) -> Self {
        Self {
            host: env.mqtt.host.clone(),
            port: env.mqtt.port,
            username: env.mqtt.username.clone(),
            client_id: env.mqtt.client_id.clone(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct SecuritySettings {
    /// Autorise la consultation (lecture seule) sans connexion — mode kiosque.
    pub anonymous_read: bool,
    /// Autorise l'envoi de commandes MQTT aux équipements (volets...).
    pub device_commands_enabled: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PushProvider {
    #[default]
    Ntfy,
    Gotify,
    Telegram,
}

/// Notifications push vers le téléphone. Le jeton d'accès (ntfy, Gotify ou
/// bot Telegram) est un secret chiffré, jamais renvoyé par l'API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PushSettings {
    pub enabled: bool,
    pub provider: PushProvider,
    /// Serveur ntfy ou Gotify (ex. : https://ntfy.sh).
    pub server_url: Option<String>,
    /// Sujet ntfy.
    pub topic: Option<String>,
    /// Destinataire Telegram : identifiant numérique ou @canal.
    pub chat_id: Option<String>,
    pub min_severity: Severity,
    /// Prévenir aussi lorsqu'une alerte est résolue.
    pub send_resolved: bool,
}

impl Default for PushSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: PushProvider::Ntfy,
            server_url: None,
            topic: None,
            chat_id: None,
            min_severity: Severity::Warning,
            send_resolved: true,
        }
    }
}

/// Notifications Web Push : envoyées aux seuls appareils abonnés depuis
/// l'interface ([`crate::webpush`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WebPushSettings {
    pub enabled: bool,
    pub min_severity: Severity,
    /// Prévenir aussi lorsqu'une alerte est résolue.
    pub send_resolved: bool,
}

impl Default for WebPushSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            min_severity: Severity::Warning,
            send_resolved: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationSettings {
    pub ui_enabled: bool,
    pub ui_min_severity: Severity,
    /// Réservé à un futur adaptateur e-mail (non disponible dans cette version).
    pub email_enabled: bool,
    pub push: PushSettings,
    pub web_push: WebPushSettings,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            ui_enabled: true,
            ui_min_severity: Severity::Warning,
            email_enabled: false,
            push: PushSettings::default(),
            web_push: WebPushSettings::default(),
        }
    }
}

/// Plages de confort utilisées par le conseil d'aération et le résumé de nuit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ComfortSettings {
    pub temperature_min: f64,
    pub temperature_max: f64,
    pub humidity_min: f64,
    pub humidity_max: f64,
    /// Plage de la nuit (heure locale « HH:MM ») du résumé de nuit.
    pub night_start: String,
    pub night_end: String,
}

impl Default for ComfortSettings {
    fn default() -> Self {
        Self {
            temperature_min: 19.0,
            temperature_max: 24.0,
            humidity_min: 35.0,
            humidity_max: 60.0,
            night_start: "20:00".into(),
            night_end: "07:00".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutomationSettings {
    /// Arrêt d'urgence : aucune commande physique ne peut être déclenchée
    /// par une automatisation.
    pub emergency_stop: bool,
    pub max_runs_per_minute: u32,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            emergency_stop: false,
            max_runs_per_minute: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Settings {
    pub general: GeneralSettings,
    pub weather: WeatherSettings,
    pub retention: RetentionSettings,
    pub cameras: CameraDisplaySettings,
    pub mqtt: MqttSettings,
    pub security: SecuritySettings,
    pub notifications: NotificationSettings,
    pub automation: AutomationSettings,
    pub energy: EnergySettings,
    pub comfort: ComfortSettings,
    pub matter: crate::matter::MatterSettings,
    pub babyphone: crate::babyphone::BabyphoneSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    General,
    Weather,
    Retention,
    Cameras,
    Mqtt,
    Security,
    Notifications,
    Automation,
    Energy,
    Comfort,
    Matter,
    Babyphone,
}

impl Section {
    pub const ALL: [Section; 12] = [
        Self::General,
        Self::Weather,
        Self::Retention,
        Self::Cameras,
        Self::Mqtt,
        Self::Security,
        Self::Notifications,
        Self::Automation,
        Self::Energy,
        Self::Comfort,
        Self::Matter,
        Self::Babyphone,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Weather => "weather",
            Self::Retention => "retention",
            Self::Cameras => "cameras",
            Self::Mqtt => "mqtt",
            Self::Security => "security",
            Self::Notifications => "notifications",
            Self::Automation => "automation",
            Self::Energy => "energy",
            Self::Comfort => "comfort",
            Self::Matter => "matter",
            Self::Babyphone => "babyphone",
        }
    }
}

impl FromStr for Section {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|x| x.as_str() == s)
            .ok_or_else(|| format!("section inconnue : {s}"))
    }
}

pub fn section_value(settings: &Settings, section: Section) -> Value {
    let value = match section {
        Section::General => serde_json::to_value(&settings.general),
        Section::Weather => serde_json::to_value(&settings.weather),
        Section::Retention => serde_json::to_value(&settings.retention),
        Section::Cameras => serde_json::to_value(&settings.cameras),
        Section::Mqtt => serde_json::to_value(&settings.mqtt),
        Section::Security => serde_json::to_value(&settings.security),
        Section::Notifications => serde_json::to_value(&settings.notifications),
        Section::Automation => serde_json::to_value(&settings.automation),
        Section::Energy => serde_json::to_value(&settings.energy),
        Section::Comfort => serde_json::to_value(&settings.comfort),
        Section::Matter => serde_json::to_value(&settings.matter),
        Section::Babyphone => serde_json::to_value(&settings.babyphone),
    };
    value.unwrap_or(Value::Null)
}

pub fn apply_section(settings: &mut Settings, section: Section, value: Value) -> Result<(), serde_json::Error> {
    match section {
        Section::General => settings.general = serde_json::from_value(value)?,
        Section::Weather => settings.weather = serde_json::from_value(value)?,
        Section::Retention => settings.retention = serde_json::from_value(value)?,
        Section::Cameras => settings.cameras = serde_json::from_value(value)?,
        Section::Mqtt => settings.mqtt = serde_json::from_value(value)?,
        Section::Security => settings.security = serde_json::from_value(value)?,
        Section::Notifications => settings.notifications = serde_json::from_value(value)?,
        Section::Automation => settings.automation = serde_json::from_value(value)?,
        Section::Energy => settings.energy = serde_json::from_value(value)?,
        Section::Comfort => settings.comfort = serde_json::from_value(value)?,
        Section::Matter => settings.matter = serde_json::from_value(value)?,
        Section::Babyphone => settings.babyphone = serde_json::from_value(value)?,
    }
    Ok(())
}

/// Validation synchrone d'une section (les vérifications nécessitant la base
/// ou le réseau sont faites dans les handlers HTTP).
pub fn validate_section(settings: &Settings, section: Section) -> AppResult<()> {
    let mut v = Validator::new();
    match section {
        Section::General => {
            let g = &settings.general;
            v.check(
                chrono_tz::Tz::from_str(&g.timezone).is_ok(),
                "timezone",
                "fuseau horaire inconnu (ex. : Europe/Paris)",
            );
            v.check(
                g.dashboard_camera_previews <= 6,
                "dashboard_camera_previews",
                "6 aperçus maximum",
            );
        }
        Section::Weather => {
            let w = &settings.weather;
            v.check(
                w.provider == "open-meteo",
                "provider",
                "seul le fournisseur open-meteo est disponible",
            );
            if let Some(lat) = w.latitude {
                v.check(
                    (-90.0..=90.0).contains(&lat),
                    "latitude",
                    "doit être comprise entre -90 et 90",
                );
            }
            if let Some(lon) = w.longitude {
                v.check(
                    (-180.0..=180.0).contains(&lon),
                    "longitude",
                    "doit être comprise entre -180 et 180",
                );
            }
            v.check(
                w.latitude.is_some() == w.longitude.is_some(),
                "longitude",
                "latitude et longitude vont de pair",
            );
            v.check(
                !w.enabled || w.latitude.is_some(),
                "latitude",
                "une localisation est requise pour activer la météo",
            );
            v.check(
                (10..=180).contains(&w.refresh_minutes),
                "refresh_minutes",
                "entre 10 et 180 minutes",
            );
            if let Some(name) = &w.location_name {
                v.check(name.chars().count() <= 120, "location_name", "120 caractères maximum");
            }
        }
        Section::Retention => {
            let r = &settings.retention;
            v.check(
                (1..=3650).contains(&r.raw_measurements_days),
                "raw_measurements_days",
                "entre 1 et 3650 jours",
            );
            v.check(
                r.hourly_measurements_days >= r.raw_measurements_days && r.hourly_measurements_days <= 36500,
                "hourly_measurements_days",
                "doit être supérieure ou égale à la rétention brute (36500 jours max.)",
            );
            for (field, value) in [
                ("events_days", r.events_days),
                ("alerts_days", r.alerts_days),
                ("commands_days", r.commands_days),
                ("automation_runs_days", r.automation_runs_days),
                ("location_points_days", r.location_points_days),
            ] {
                v.check((1..=3650).contains(&value), field, "entre 1 et 3650 jours");
            }
        }
        Section::Cameras => {
            let c = &settings.cameras;
            v.check(
                ["auto", "1", "2", "3", "4"].contains(&c.layout.as_str()),
                "layout",
                "disposition inconnue",
            );
            v.check(
                (1..=16).contains(&c.max_simultaneous_streams),
                "max_simultaneous_streams",
                "entre 1 et 16 flux",
            );
            v.check(
                (1..=90).contains(&c.recording_retention_days),
                "recording_retention_days",
                "entre 1 et 90 jours",
            );
            v.check(
                (10..=MAX_RECORDING_SECONDS).contains(&c.recording_default_seconds),
                "recording_default_seconds",
                format!("entre 10 et {MAX_RECORDING_SECONDS} secondes"),
            );
            v.check(
                c.pre_record_seconds <= MAX_PRE_RECORD_SECONDS,
                "pre_record_seconds",
                format!("entre 0 (désactivé) et {MAX_PRE_RECORD_SECONDS} secondes"),
            );
        }
        Section::Mqtt => {
            let m = &settings.mqtt;
            // Mode mixte : hôte du pont, nécessaire même sans connexion du
            // tableau de bord.
            let host_needed = match m.mode {
                MqttMode::External => m.enabled,
                MqttMode::Internal => false,
                MqttMode::Mixed => true,
            };
            v.check(
                !host_needed || !m.host.trim().is_empty(),
                "host",
                "l'hôte du broker est obligatoire",
            );
            v.check(
                m.host.is_empty() || crate::netguard::is_valid_hostname(&m.host),
                "host",
                "hôte invalide",
            );
            v.check(m.port > 0, "port", "port invalide");
            v.check(
                !m.client_id.is_empty()
                    && m.client_id.len() <= 64
                    && m.client_id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "client_id",
                "1 à 64 caractères parmi lettres, chiffres, - et _",
            );
            if let Some(user) = &m.username {
                v.check(user.chars().count() <= 128, "username", "128 caractères maximum");
            }
            v.check(
                (5..=600).contains(&m.keep_alive_seconds),
                "keep_alive_seconds",
                "entre 5 et 600 secondes",
            );
            v.check(
                (1..=60).contains(&m.reconnect_min_seconds),
                "reconnect_min_seconds",
                "entre 1 et 60 secondes",
            );
            v.check(
                m.reconnect_max_seconds >= m.reconnect_min_seconds && m.reconnect_max_seconds <= 3600,
                "reconnect_max_seconds",
                "doit être ≥ au délai minimal et ≤ 3600 secondes",
            );
            v.check(
                m.discovery_filters.len() <= 20,
                "discovery_filters",
                "20 filtres maximum",
            );
            for filter in &m.discovery_filters {
                if let Err(e) = validate_filter(filter) {
                    v.add("discovery_filters", format!("« {filter} » : {e}"));
                }
            }
            let prefix = m.ha_discovery_prefix.as_str();
            v.check(
                !prefix.is_empty()
                    && prefix.len() <= 64
                    && !prefix.contains(['+', '#'])
                    && !prefix.starts_with('/')
                    && !prefix.ends_with('/')
                    && validate_filter(prefix).is_ok(),
                "ha_discovery_prefix",
                "préfixe de topic sans jokers ni « / » en début ou fin (64 caractères max.)",
            );
        }
        Section::Security => {}
        Section::Notifications => {
            v.check(
                !settings.notifications.email_enabled,
                "email_enabled",
                "l'adaptateur e-mail n'est pas encore disponible dans cette version",
            );
            v.check(
                settings.notifications.ui_min_severity != Severity::Debug,
                "ui_min_severity",
                "niveau trop bas",
            );
            v.extend(crate::push::validate_settings(&settings.notifications.push));
        }
        Section::Automation => {
            v.check(
                (1..=600).contains(&settings.automation.max_runs_per_minute),
                "max_runs_per_minute",
                "entre 1 et 600 exécutions par minute",
            );
        }
        Section::Energy => {
            v.extend(crate::energy::validate_settings(&settings.energy));
        }
        Section::Matter => {
            v.extend(crate::matter::validate_settings(&settings.matter));
        }
        Section::Babyphone => {
            v.extend(crate::babyphone::validate_settings(&settings.babyphone));
        }
        Section::Comfort => {
            let c = &settings.comfort;
            v.check(
                c.temperature_min.is_finite() && (5.0..=35.0).contains(&c.temperature_min),
                "temperature_min",
                "entre 5 et 35 °C",
            );
            v.check(
                c.temperature_max.is_finite() && c.temperature_max > c.temperature_min && c.temperature_max <= 35.0,
                "temperature_max",
                "supérieure au minimum, 35 °C au plus",
            );
            v.check(
                c.humidity_min.is_finite() && (0.0..=100.0).contains(&c.humidity_min),
                "humidity_min",
                "entre 0 et 100 %",
            );
            v.check(
                c.humidity_max.is_finite() && c.humidity_max > c.humidity_min && c.humidity_max <= 100.0,
                "humidity_max",
                "supérieure au minimum, 100 % au plus",
            );
            let start = crate::automation::parse_hhmm(&c.night_start);
            let end = crate::automation::parse_hhmm(&c.night_end);
            v.check(start.is_some(), "night_start", "heure au format HH:MM attendue");
            v.check(end.is_some(), "night_end", "heure au format HH:MM attendue");
            v.check(
                start.is_none() || end.is_none() || start != end,
                "night_end",
                "la fin doit différer du début",
            );
        }
    }
    v.finish()
}

pub struct SettingsStore {
    inner: RwLock<Settings>,
    version: watch::Sender<u64>,
}

impl SettingsStore {
    pub fn new(settings: Settings) -> Self {
        let (version, _) = watch::channel(0);
        Self {
            inner: RwLock::new(settings),
            version,
        }
    }

    /// Charge les paramètres ; les valeurs MQTT initiales proviennent des
    /// variables d'environnement tant qu'elles n'ont pas été enregistrées.
    pub async fn load(db: &PgPool, env: &AppConfig) -> anyhow::Result<Self> {
        let rows: Vec<(String, Value)> = sqlx::query_as("SELECT key, value FROM settings").fetch_all(db).await?;
        let mut settings = Settings {
            mqtt: MqttSettings::from_env(env),
            ..Settings::default()
        };
        let mut has_mqtt = false;
        for (key, value) in rows {
            let Ok(section) = key.parse::<Section>() else { continue };
            has_mqtt |= section == Section::Mqtt;
            if let Err(err) = apply_section(&mut settings, section, value) {
                tracing::warn!(section = key, error = %err, "paramètres illisibles, valeurs par défaut utilisées");
            }
        }
        let store = Self::new(settings);
        if !has_mqtt {
            store.persist(db, Section::Mqtt).await?;
        }
        Ok(store)
    }

    pub fn get(&self) -> Settings {
        self.inner.read().expect("verrou des paramètres").clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    async fn persist(&self, db: &PgPool, section: Section) -> anyhow::Result<()> {
        let value = section_value(&self.get(), section);
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        )
        .bind(section.as_str())
        .bind(value)
        .execute(db)
        .await?;
        Ok(())
    }

    /// Valide puis enregistre une section complète.
    pub async fn update(&self, db: &PgPool, section: Section, value: Value) -> AppResult<Settings> {
        let mut next = self.get();
        apply_section(&mut next, section, value)
            .map_err(|e| AppError::BadRequest(format!("paramètres « {} » invalides : {e}", section.as_str())))?;
        validate_section(&next, section)?;
        self.store(db, section, next).await
    }

    /// Modifie une section via une fonction (usage interne).
    pub async fn modify(&self, db: &PgPool, section: Section, f: impl FnOnce(&mut Settings)) -> AppResult<Settings> {
        let mut next = self.get();
        f(&mut next);
        validate_section(&next, section)?;
        self.store(db, section, next).await
    }

    /// Remplace les paramètres en mémoire par des valeurs déjà validées et
    /// enregistrées par l'appelant (import d'une configuration, dans une
    /// transaction), puis prévient les services concernés.
    pub fn replace_stored(&self, next: Settings) {
        *self.inner.write().expect("verrou des paramètres") = next;
        self.version.send_modify(|v| *v += 1);
    }

    async fn store(&self, db: &PgPool, section: Section, next: Settings) -> AppResult<Settings> {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        )
        .bind(section.as_str())
        .bind(section_value(&next, section))
        .execute(db)
        .await?;
        *self.inner.write().expect("verrou des paramètres") = next.clone();
        self.version.send_modify(|v| *v += 1);
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_valid() {
        let s = Settings {
            mqtt: MqttSettings {
                host: "192.168.1.171".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        for section in Section::ALL {
            validate_section(&s, section).unwrap_or_else(|e| panic!("{section:?}: {e:?}"));
        }
    }

    #[test]
    fn partial_section_keeps_defaults() {
        let mut s = Settings::default();
        apply_section(&mut s, Section::Retention, json!({"raw_measurements_days": 30})).unwrap();
        assert_eq!(s.retention.raw_measurements_days, 30);
        assert_eq!(s.retention.events_days, 90);
    }

    #[test]
    fn weather_requires_location_when_enabled() {
        let mut s = Settings::default();
        s.weather.enabled = true;
        let err = validate_section(&s, Section::Weather).unwrap_err();
        match err {
            AppError::Validation(fields) => assert!(fields.iter().any(|f| f.field == "latitude")),
            other => panic!("erreur inattendue {other:?}"),
        }
    }

    #[test]
    fn retention_hourly_must_cover_raw() {
        let mut s = Settings::default();
        s.retention.raw_measurements_days = 100;
        s.retention.hourly_measurements_days = 50;
        assert!(validate_section(&s, Section::Retention).is_err());
    }

    #[test]
    fn invalid_discovery_filter_is_rejected() {
        let mut s = Settings::default();
        s.mqtt.host = "192.168.1.171".into();
        s.mqtt.discovery_filters = vec!["Shelly/#/bad".into()];
        assert!(validate_section(&s, Section::Mqtt).is_err());
    }

    #[test]
    fn email_notifications_are_not_available_yet() {
        let mut s = Settings::default();
        s.notifications.email_enabled = true;
        assert!(validate_section(&s, Section::Notifications).is_err());
    }

    #[test]
    fn push_channel_requires_provider_fields() {
        let mut s = Settings::default();
        s.notifications.push.enabled = true;
        assert!(
            validate_section(&s, Section::Notifications).is_err(),
            "serveur et sujet ntfy requis"
        );
        s.notifications.push.server_url = Some("https://ntfy.sh".into());
        s.notifications.push.topic = Some("maison-alertes".into());
        validate_section(&s, Section::Notifications).unwrap();
        s.notifications.push.provider = PushProvider::Telegram;
        assert!(
            validate_section(&s, Section::Notifications).is_err(),
            "destinataire Telegram requis"
        );
        s.notifications.push.chat_id = Some("-1001234567890".into());
        validate_section(&s, Section::Notifications).unwrap();
    }

    #[test]
    fn comfort_ranges_must_be_ordered() {
        let mut s = Settings::default();
        validate_section(&s, Section::Comfort).unwrap();
        s.comfort.temperature_max = 18.0;
        assert!(validate_section(&s, Section::Comfort).is_err());
        let mut s = Settings::default();
        s.comfort.night_end = "20:00".into();
        assert!(validate_section(&s, Section::Comfort).is_err(), "nuit vide");
        s.comfort.night_end = "7h".into();
        assert!(validate_section(&s, Section::Comfort).is_err());
    }

    #[test]
    fn unknown_timezone_is_rejected() {
        let mut s = Settings::default();
        s.general.timezone = "Mars/Olympus".into();
        assert!(validate_section(&s, Section::General).is_err());
    }

    #[test]
    fn pre_recording_is_bounded_and_off_by_default() {
        let mut s = Settings::default();
        assert_eq!(s.cameras.pre_record_seconds, 0);
        s.cameras.pre_record_seconds = MAX_PRE_RECORD_SECONDS;
        assert!(validate_section(&s, Section::Cameras).is_ok());
        s.cameras.pre_record_seconds = MAX_PRE_RECORD_SECONDS + 1;
        assert!(validate_section(&s, Section::Cameras).is_err());
    }
}
