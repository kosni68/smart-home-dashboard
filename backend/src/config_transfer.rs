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

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

pub async fn export(state: &AppState, passphrase: Option<&str>) -> AppResult<ConfigFile> {
    let db = &state.db;
    let current = state.settings.get();
    let settings = Section::ALL
        .into_iter()
        .map(|s| (s.as_str().to_string(), section_value(&current, s)))
        .collect();
    let rooms = rooms::list(db)
        .await?
        .into_iter()
        .map(|r| RoomEntry {
            id: r.id,
            name: r.name,
            icon: r.icon,
            sort_order: r.sort_order,
        })
        .collect();

    let mut bindings: HashMap<Uuid, Vec<BindingEntry>> = HashMap::new();
    for b in devices::list_bindings(db, None).await? {
        bindings.entry(b.device_id).or_default().push(BindingEntry {
            id: b.id,
            topic: b.topic,
            include_subtopics: b.include_subtopics,
            enabled: b.enabled,
            decoder: b.decoder,
            stale_after_seconds: Some(b.stale_after_seconds),
            offline_after_seconds: Some(b.offline_after_seconds),
        });
    }
    let devices = devices::list_devices(db, None, None)
        .await?
        .into_iter()
        .map(|d| DeviceEntry {
            bindings: bindings.remove(&d.id).unwrap_or_default(),
            id: d.id,
            room_id: d.room_id,
            name: d.name,
            kind: d.kind,
            enabled: d.enabled,
            capabilities: d.capabilities,
            config: d.config,
        })
        .collect();

    let cameras: Vec<CameraEntry> = cameras::list_cameras(db)
        .await?
        .into_iter()
        .map(|c| CameraEntry {
            id: c.id,
            name: c.name,
            location: c.location,
            room_id: c.room_id,
            stream_url: c.stream_url,
            substream_url: c.substream_url,
            enabled: c.enabled,
            protocol: c.protocol,
            transcode: c.transcode,
            always_on: c.always_on,
            sort_order: c.sort_order,
            onvif_enabled: c.onvif_enabled,
            onvif_port: c.onvif_port,
            motion_detection: c.motion_detection,
            motion_sensitivity: c.motion_sensitivity,
        })
        .collect();

    let alert_rules = alerts::list_rules(db)
        .await?
        .into_iter()
        .map(|r| AlertRuleEntry {
            id: r.id,
            name: r.name,
            kind: r.kind,
            enabled: r.enabled,
            device_id: r.device_id,
            camera_id: r.camera_id,
            threshold: r.threshold,
            measurement_kind: r.measurement_kind,
            hysteresis: r.hysteresis,
            delay_seconds: r.delay_seconds,
            severity: r.severity,
            renotify_after_seconds: r.renotify_after_seconds,
        })
        .collect();

    let automations = automation::list_rules(db)
        .await?
        .into_iter()
        .map(|r| AutomationEntry {
            id: r.id,
            name: r.name,
            description: r.description,
            enabled: r.enabled,
            definition: r.definition,
            min_interval_seconds: r.min_interval_seconds,
        })
        .collect();

    let images: Vec<(Uuid, String, Vec<u8>)> = sqlx::query_as(
        "SELECT id, image_type, image FROM floor_plans WHERE image IS NOT NULL AND image_type IS NOT NULL",
    )
    .fetch_all(db)
    .await?;
    let mut images: HashMap<Uuid, PlanImage> = images
        .into_iter()
        .map(|(id, content_type, bytes)| {
            (
                id,
                PlanImage {
                    content_type,
                    data: crypto::base64(&bytes),
                },
            )
        })
        .collect();
    let floor_plans = floor_plans::list(db)
        .await?
        .into_iter()
        .map(|p| FloorPlanEntry {
            image: images.remove(&p.id),
            id: p.id,
            name: p.name,
            sort_order: p.sort_order,
            items: p.items.0,
        })
        .collect();

    let discovery_ignored = sqlx::query_scalar("SELECT key FROM discovery_ignored ORDER BY key")
        .fetch_all(db)
        .await?;

    let secrets = match passphrase {
        Some(p) => Some(seal_secrets(state, &cameras, p).await?),
        None => None,
    };

    Ok(ConfigFile {
        format: FORMAT,
        version: FORMAT_VERSION,
        exported_at: Utc::now(),
        app_version: crate::VERSION,
        settings,
        rooms,
        devices,
        cameras,
        alert_rules,
        automations,
        floor_plans,
        discovery_ignored,
        secrets,
    })
}

async fn seal_secrets(state: &AppState, cams: &[CameraEntry], passphrase: &str) -> AppResult<Sealed> {
    let mut bundle = SecretBundle {
        mqtt_password: crypto::get_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY).await?,
        push_token: crypto::get_secret(&state.db, &state.crypto, push::TOKEN_SECRET_KEY).await?,
        cameras: BTreeMap::new(),
    };
    for cam in cams {
        if let Some(raw) = crypto::get_secret(&state.db, &state.crypto, &cameras::secret_key(cam.id)).await? {
            let creds = serde_json::from_str(&raw).map_err(anyhow::Error::from)?;
            bundle.cameras.insert(cam.id, creds);
        }
    }
    let plaintext = serde_json::to_vec(&bundle).map_err(anyhow::Error::from)?;
    Ok(crypto::seal_with_passphrase(passphrase, SECRETS_CONTEXT, &plaintext)?)
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Chaque section importée remplace la configuration existante.
    #[default]
    Replace,
    /// Ajout et mise à jour seulement : rien n'est supprimé.
    Merge,
}

/// Requête d'import. Volontairement sans `Debug` (phrase de passe).
#[derive(Deserialize)]
pub struct ImportRequest {
    pub file: Map<String, Value>,
    #[serde(default)]
    pub mode: ImportMode,
    /// Sections à importer ; à défaut, toutes celles du fichier.
    #[serde(default)]
    pub sections: Option<Vec<String>>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct SectionReport {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    /// Éléments supprimés (mode remplacement).
    pub deleted_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretsStatus {
    /// Le fichier ne contient aucun secret.
    None,
    /// Secrets chiffrés présents mais phrase de passe non fournie : ignorés.
    Locked,
    /// Secrets déchiffrés (importés, hors aperçu).
    Unlocked,
}

#[derive(Debug, Serialize)]
pub struct ImportReport {
    pub dry_run: bool,
    pub mode: ImportMode,
    pub exported_at: Option<String>,
    pub app_version: Option<String>,
    /// Sections présentes dans le fichier.
    pub available: Vec<&'static str>,
    /// Effet sur chaque section importée.
    pub sections: BTreeMap<&'static str, SectionReport>,
    /// Paramètres remplacés (section `settings`).
    pub settings_sections: Vec<&'static str>,
    pub secrets: SecretsStatus,
    pub warnings: Vec<String>,
}

/// Configuration actuelle (identifiants et noms) servant à la validation des
/// références et au bilan.
#[derive(Default)]
struct Current {
    rooms: HashMap<Uuid, String>,
    devices: HashMap<Uuid, String>,
    /// Type et capacités de chaque équipement.
    device_meta: HashMap<Uuid, (String, Value)>,
    cameras: HashMap<Uuid, String>,
    camera_features: HashMap<Uuid, CameraFeatures>,
    alert_rules: HashMap<Uuid, String>,
    automations: HashMap<Uuid, String>,
    floor_plans: HashMap<Uuid, String>,
    discovery_ignored: HashSet<String>,
}

async fn load_current(db: &PgPool) -> Result<Current, sqlx::Error> {
    let pairs = |sql: &'static str| async move {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(sql).fetch_all(db).await?;
        Ok::<_, sqlx::Error>(rows.into_iter().collect::<HashMap<_, _>>())
    };
    let devices: Vec<(Uuid, String, String, Value)> =
        sqlx::query_as("SELECT id, name, kind, capabilities FROM devices")
            .fetch_all(db)
            .await?;
    let cams: Vec<(Uuid, String, bool, bool)> =
        sqlx::query_as("SELECT id, name, onvif_enabled, motion_detection FROM cameras")
            .fetch_all(db)
            .await?;
    let ignored: Vec<String> = sqlx::query_scalar("SELECT key FROM discovery_ignored")
        .fetch_all(db)
        .await?;
    Ok(Current {
        rooms: pairs("SELECT id, name FROM rooms").await?,
        devices: devices.iter().map(|(id, name, ..)| (*id, name.clone())).collect(),
        device_meta: devices
            .into_iter()
            .map(|(id, _, kind, caps)| (id, (kind, caps)))
            .collect(),
        cameras: cams.iter().map(|(id, name, ..)| (*id, name.clone())).collect(),
        camera_features: cams
            .into_iter()
            .map(|(id, _, onvif, motion)| (id, CameraFeatures { onvif, motion }))
            .collect(),
        alert_rules: pairs("SELECT id, name FROM alert_rules").await?,
        automations: pairs("SELECT id, name FROM automation_rules").await?,
        floor_plans: pairs("SELECT id, name FROM floor_plans").await?,
        discovery_ignored: ignored.into_iter().collect(),
    })
}

/// Import validé, prêt à être appliqué.
#[derive(Default)]
struct Plan {
    settings: Option<(Settings, Vec<Section>)>,
    rooms: Option<Vec<RoomEntry>>,
    devices: Option<Vec<DeviceEntry>>,
    cameras: Option<Vec<CameraEntry>>,
    /// Identifiants contenus dans les URL des caméras.
    url_credentials: Vec<(Uuid, Credentials)>,
    alert_rules: Option<Vec<AlertRuleEntry>>,
    automations: Option<Vec<AutomationEntry>>,
    floor_plans: Option<Vec<FloorPlanEntry>>,
    /// Images décodées : type vérifié d'après la signature, octets.
    images: HashMap<Uuid, (&'static str, Vec<u8>)>,
    discovery_ignored: Option<Vec<String>>,
    secrets: Option<SecretBundle>,
}

/// Accumulateur des erreurs et avertissements de l'import.
#[derive(Default)]
struct Checks {
    errors: Vec<FieldError>,
    warnings: Vec<String>,
}

impl Checks {
    fn error(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.errors.push(FieldError::new(field, message));
    }

    /// Erreurs d'une validation existante, rattachées à l'élément `prefix`.
    fn nest(&mut self, prefix: &str, name: &str, result: AppResult<()>) -> AppResult<()> {
        match result {
            Ok(()) => Ok(()),
            Err(AppError::Validation(fields)) => {
                self.nest_fields(prefix, name, fields);
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    fn nest_fields(&mut self, prefix: &str, name: &str, fields: Vec<FieldError>) {
        for f in fields {
            self.error(format!("{prefix}.{}", f.field), format!("« {name} » : {}", f.message));
        }
    }

    /// Erreurs de validation d'une section de paramètres.
    fn nest_section(&mut self, section: Section, result: AppResult<()>) -> AppResult<()> {
        match result {
            Ok(()) => Ok(()),
            Err(AppError::Validation(fields)) => {
                for f in fields {
                    self.error(format!("settings.{}.{}", section.as_str(), f.field), f.message);
                }
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    fn unique_ids(&mut self, section: &str, ids: impl Iterator<Item = Uuid>) {
        let mut seen = HashSet::new();
        for (i, id) in ids.enumerate() {
            if !seen.insert(id) {
                self.error(format!("{section}.{i}.id"), format!("identifiant en double : {id}"));
            }
        }
    }
}

/// Section du fichier lue élément par élément (erreurs localisées).
fn parse_list<T: DeserializeOwned>(file: &Map<String, Value>, key: &str, checks: &mut Checks) -> Option<Vec<T>> {
    let value = file.get(key).filter(|v| !v.is_null())?;
    let Some(items) = value.as_array() else {
        checks.error(key, "liste attendue");
        return None;
    };
    if items.len() > MAX_ENTRIES {
        checks.error(key, format!("{MAX_ENTRIES} éléments maximum"));
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        match T::deserialize(item) {
            Ok(v) => out.push(v),
            Err(e) => {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("élément");
                checks.error(format!("{key}.{i}"), format!("« {name} » illisible : {e}"));
            }
        }
    }
    Some(out)
}

/// Identifiants après import : ceux du fichier (remplacement), ou ceux du
/// fichier ajoutés aux existants (fusion), ou les existants (section non importée).
fn final_ids<'a, V>(
    current: &HashMap<Uuid, V>,
    incoming: Option<impl Iterator<Item = &'a Uuid>>,
    mode: ImportMode,
) -> HashSet<Uuid> {
    match incoming {
        None => current.keys().copied().collect(),
        Some(ids) => {
            let mut out: HashSet<Uuid> = ids.copied().collect();
            if mode == ImportMode::Merge {
                out.extend(current.keys().copied());
            }
            out
        }
    }
}

fn summarize<'a>(
    current: &HashMap<Uuid, String>,
    incoming: impl Iterator<Item = &'a Uuid>,
    mode: ImportMode,
) -> SectionReport {
    let ids: HashSet<Uuid> = incoming.copied().collect();
    let updated = ids.iter().filter(|id| current.contains_key(id)).count();
    let mut deleted_names: Vec<String> = match mode {
        ImportMode::Merge => Vec::new(),
        ImportMode::Replace => current
            .iter()
            .filter(|(id, _)| !ids.contains(id))
            .map(|(_, name)| name.clone())
            .collect(),
    };
    deleted_names.sort();
    SectionReport {
        created: ids.len() - updated,
        updated,
        deleted: deleted_names.len(),
        deleted_names,
    }
}

pub async fn import(state: &AppState, req: ImportRequest, username: &str) -> AppResult<ImportReport> {
    let file = &req.file;
    if file.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(AppError::BadRequest(
            "ce fichier n'est pas une configuration exportée par le tableau de bord".into(),
        ));
    }
    match file.get("version").and_then(Value::as_u64) {
        Some(v) if (1..=FORMAT_VERSION).contains(&v) => {}
        Some(v) if v > FORMAT_VERSION => {
            return Err(AppError::BadRequest(
                "fichier produit par une version plus récente du tableau de bord : mettez-le à jour avant d'importer"
                    .into(),
            ));
        }
        _ => return Err(AppError::BadRequest("version du fichier invalide".into())),
    }
    let available: Vec<&'static str> = SECTIONS
        .into_iter()
        .filter(|s| file.get(*s).is_some_and(|v| !v.is_null()))
        .collect();
    let selected: Vec<&'static str> = match &req.sections {
        None => available.clone(),
        Some(names) => {
            if let Some(unknown) = names.iter().find(|n| !SECTIONS.contains(&n.as_str())) {
                return Err(AppError::field("sections", format!("section inconnue : {unknown}")));
            }
            available
                .iter()
                .copied()
                .filter(|s| names.iter().any(|n| n == s))
                .collect()
        }
    };
    let wants = |s: &str| selected.contains(&s);
    let mode = req.mode;
    let mut checks = Checks::default();
    let current = load_current(&state.db).await?;

    let mut plan = Plan {
        rooms: wants("rooms").then(|| parse_list(file, "rooms", &mut checks)).flatten(),
        devices: wants("devices")
            .then(|| parse_list(file, "devices", &mut checks))
            .flatten(),
        cameras: wants("cameras")
            .then(|| parse_list(file, "cameras", &mut checks))
            .flatten(),
        alert_rules: wants("alert_rules")
            .then(|| parse_list(file, "alert_rules", &mut checks))
            .flatten(),
        automations: wants("automations")
            .then(|| parse_list(file, "automations", &mut checks))
            .flatten(),
        floor_plans: wants("floor_plans")
            .then(|| parse_list(file, "floor_plans", &mut checks))
            .flatten(),
        discovery_ignored: wants("discovery_ignored")
            .then(|| parse_list(file, "discovery_ignored", &mut checks))
            .flatten(),
        ..Plan::default()
    };
    if !checks.errors.is_empty() {
        return Err(AppError::Validation(checks.errors));
    }

    let final_rooms = final_ids(
        &current.rooms,
        plan.rooms.as_ref().map(|v| v.iter().map(|r| &r.id)),
        mode,
    );
    let final_devices = final_ids(
        &current.devices,
        plan.devices.as_ref().map(|v| v.iter().map(|d| &d.id)),
        mode,
    );
    let final_cameras = final_ids(
        &current.cameras,
        plan.cameras.as_ref().map(|v| v.iter().map(|c| &c.id)),
        mode,
    );
    let mut ctx = context(&current, &plan, &final_devices, &final_cameras);

    if wants("settings") {
        plan.settings = check_settings(state, file, &final_devices, &ctx, &mut checks).await?;
    }
    // Position de la maison après import (scénarios liés au soleil).
    let weather = match &plan.settings {
        Some((next, _)) => next.weather.clone(),
        None => state.settings.get().weather,
    };
    ctx.location = sun::Location::from_settings(&weather);
    if let Some(rooms) = &mut plan.rooms {
        check_rooms(rooms, &current, mode, &mut checks)?;
    }
    if let Some(devices) = &mut plan.devices {
        check_devices(devices, &current, &final_rooms, &mut checks)?;
    }
    if let Some(cams) = &mut plan.cameras {
        plan.url_credentials = check_cameras(state, cams, &final_rooms, &mut checks).await?;
    }
    if let Some(rules) = &mut plan.alert_rules {
        check_alert_rules(rules, &final_devices, &final_cameras, &mut checks)?;
    }
    if let Some(rules) = &mut plan.automations {
        check_automations(rules, &ctx, &mut checks);
    }
    if let Some(plans) = &mut plan.floor_plans {
        plan.images = check_floor_plans(plans, &final_devices, &final_cameras, &mut checks)?;
    }
    if let Some(keys) = &mut plan.discovery_ignored {
        check_discovery(keys, &mut checks);
    }
    let passphrase = req.passphrase.as_deref().filter(|p| !p.is_empty());
    let secrets = match file.get("secrets").filter(|v| !v.is_null()) {
        None => SecretsStatus::None,
        Some(_) if passphrase.is_none() => {
            checks.warnings.push(
                "Le fichier contient des mots de passe chiffrés : ils ne sont importés qu'avec la phrase de passe choisie à l'export."
                    .into(),
            );
            SecretsStatus::Locked
        }
        Some(sealed) => {
            plan.secrets = open_secrets(sealed, passphrase.unwrap_or_default(), &final_cameras, &mut checks);
            SecretsStatus::Unlocked
        }
    };
    if !checks.errors.is_empty() {
        return Err(AppError::Validation(checks.errors));
    }

    let mut sections = BTreeMap::new();
    if let Some(r) = &plan.rooms {
        sections.insert("rooms", summarize(&current.rooms, r.iter().map(|x| &x.id), mode));
    }
    if let Some(d) = &plan.devices {
        sections.insert("devices", summarize(&current.devices, d.iter().map(|x| &x.id), mode));
    }
    if let Some(c) = &plan.cameras {
        sections.insert("cameras", summarize(&current.cameras, c.iter().map(|x| &x.id), mode));
    }
    if let Some(r) = &plan.alert_rules {
        sections.insert(
            "alert_rules",
            summarize(&current.alert_rules, r.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(a) = &plan.automations {
        sections.insert(
            "automations",
            summarize(&current.automations, a.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(p) = &plan.floor_plans {
        sections.insert(
            "floor_plans",
            summarize(&current.floor_plans, p.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(keys) = &plan.discovery_ignored {
        let created = keys.iter().filter(|k| !current.discovery_ignored.contains(*k)).count();
        let deleted = match mode {
            ImportMode::Merge => 0,
            ImportMode::Replace => current.discovery_ignored.iter().filter(|k| !keys.contains(k)).count(),
        };
        sections.insert(
            "discovery_ignored",
            SectionReport {
                created,
                updated: keys.len() - created,
                deleted,
                deleted_names: Vec::new(),
            },
        );
    }
    let report = ImportReport {
        dry_run: req.dry_run,
        mode,
        exported_at: file.get("exported_at").and_then(Value::as_str).map(str::to_string),
        app_version: file.get("app_version").and_then(Value::as_str).map(str::to_string),
        available,
        settings_sections: plan
            .settings
            .as_ref()
            .map(|(_, s)| s.iter().map(|x| x.as_str()).collect())
            .unwrap_or_default(),
        sections,
        secrets,
        warnings: checks.warnings,
    };
    if req.dry_run {
        return Ok(report);
    }

    let deleted_cameras = apply(state, &plan, mode).await?;
    after_apply(state, &plan, &deleted_cameras).await?;
    let mut imported: Vec<&str> = report.sections.keys().copied().collect();
    if plan.settings.is_some() {
        imported.insert(0, "settings");
    }
    state.events.emit(NewEvent::new(
        Category::Config,
        Severity::Info,
        format!("user:{username}"),
        format!(
            "Configuration importée ({}) : {}",
            match mode {
                ImportMode::Replace => "remplacement",
                ImportMode::Merge => "fusion",
            },
            imported.join(", ")
        ),
    ));
    if plan.secrets.is_some() {
        state.events.emit(NewEvent::new(
            Category::Security,
            Severity::Info,
            format!("user:{username}"),
            "Mots de passe et jetons importés depuis un fichier de configuration",
        ));
    }
    Ok(report)
}

/// Contexte de validation des scénarios : équipements et caméras après
/// import (la position de la maison est renseignée d'après les paramètres).
fn context(
    current: &Current,
    plan: &Plan,
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
) -> ValidationContext {
    let mut devices: HashMap<Uuid, (String, Value)> = current.device_meta.clone();
    for d in plan.devices.iter().flatten() {
        devices.insert(d.id, (d.kind.clone(), d.capabilities.clone()));
    }
    let mut cams = current.camera_features.clone();
    for c in plan.cameras.iter().flatten() {
        cams.insert(
            c.id,
            CameraFeatures {
                onvif: c.onvif_enabled,
                motion: c.motion_detection,
            },
        );
    }
    ValidationContext {
        location: None,
        devices: devices
            .into_iter()
            .filter(|(id, _)| final_devices.contains(id))
            .map(|(id, (kind, caps))| (id, (kind, serde_json::from_value(caps).unwrap_or_default())))
            .collect(),
        cameras: cams.into_iter().filter(|(id, _)| final_cameras.contains(id)).collect(),
    }
}

async fn check_settings(
    state: &AppState,
    file: &Map<String, Value>,
    final_devices: &HashSet<Uuid>,
    ctx: &ValidationContext,
    checks: &mut Checks,
) -> AppResult<Option<(Settings, Vec<Section>)>> {
    let Some(map) = file.get("settings").and_then(Value::as_object) else {
        checks.error("settings", "objet attendu");
        return Ok(None);
    };
    let before = state.settings.get();
    let mut next = before.clone();
    let mut sections = Vec::new();
    for (key, value) in map {
        let Ok(section) = key.parse::<Section>() else {
            checks
                .warnings
                .push(format!("Paramètres « {key} » inconnus : ignorés."));
            continue;
        };
        match apply_section(&mut next, section, value.clone()) {
            Ok(()) => sections.push(section),
            Err(e) => checks.error(format!("settings.{key}"), format!("paramètres illisibles : {e}")),
        }
    }

    // Références vers des équipements absents après import : retirées.
    let kind = |id: &Uuid| ctx.devices.get(id).map(|(k, _)| k.as_str());
    if sections.contains(&Section::General) {
        if let Some(id) = next.general.outdoor_device_id.filter(|id| !final_devices.contains(id)) {
            checks
                .warnings
                .push(format!("Capteur extérieur introuvable ({id}) : à choisir de nouveau."));
            next.general.outdoor_device_id = None;
        }
    }
    if sections.contains(&Section::Babyphone) {
        let b = &mut next.babyphone;
        if let Some(id) = b.camera_id.filter(|id| !ctx.cameras.contains_key(id)) {
            checks
                .warnings
                .push(format!("Babyphone : caméra introuvable ({id}), à choisir de nouveau."));
            b.camera_id = None;
        }
        if let Some(id) = b.sensor_device_id.filter(|id| !final_devices.contains(id)) {
            checks
                .warnings
                .push(format!("Babyphone : capteur introuvable ({id}), à choisir de nouveau."));
            b.sensor_device_id = None;
        }
    }
    if sections.contains(&Section::Energy) {
        for (role, metric) in next.energy.roles.entries_mut() {
            let Some(m) = metric.as_ref() else { continue };
            if validate_kind_name(&m.kind).is_err() {
                checks.error(format!("settings.energy.roles.{role}.kind"), "type de mesure invalide");
            }
            if !final_devices.contains(&m.device_id) {
                checks.warnings.push(format!(
                    "Énergie : équipement introuvable pour « {role} », rôle retiré."
                ));
                *metric = None;
            }
        }
    }
    if sections.contains(&Section::Matter) {
        let before_count = next.matter.devices.len();
        next.matter
            .devices
            .retain(|id| kind(id).is_some_and(|k| k != "energy_meter" && !is_gate_kind(k)));
        let removed = before_count - next.matter.devices.len();
        if removed > 0 {
            checks.warnings.push(format!(
                "Commande vocale : {removed} équipement(s) introuvable(s) ou non exposable(s) retiré(s)."
            ));
        }
    }
    for section in &sections {
        checks.nest_section(*section, validate_section(&next, *section))?;
    }
    if !checks.errors.is_empty() {
        return Ok(None);
    }

    // Mêmes protections réseau (SSRF) que depuis l'interface.
    if sections.contains(&Section::Mqtt) {
        let host = next.mqtt.host.trim();
        if !host.is_empty() && host != state.config.mqtt.host {
            if let Err(e) = state.network.resolve_and_check(host, next.mqtt.port).await {
                checks.error("settings.mqtt.host", e);
            }
        }
    }
    if sections.contains(&Section::Notifications) {
        checks.nest_section(
            Section::Notifications,
            push::check_server(&state.network, &next.notifications.push).await,
        )?;
    }
    if sections.contains(&Section::Security) {
        if next.security.device_commands_enabled && !before.security.device_commands_enabled {
            checks
                .warnings
                .push("L'import autorise les commandes physiques (volets, prises, portails).".into());
        }
        if next.security.anonymous_read && !before.security.anonymous_read {
            checks
                .warnings
                .push("L'import active la consultation sans connexion (mode kiosque).".into());
        }
    }
    sections.sort_by_key(|s| Section::ALL.iter().position(|x| x == s));
    Ok(Some((next, sections)))
}

fn check_rooms(rooms: &mut [RoomEntry], current: &Current, mode: ImportMode, checks: &mut Checks) -> AppResult<()> {
    checks.unique_ids("rooms", rooms.iter().map(|r| r.id));
    let ids: HashSet<Uuid> = rooms.iter().map(|r| r.id).collect();
    let mut names = HashSet::new();
    for (i, r) in rooms.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        r.icon = r.icon.take().filter(|icon| !icon.is_empty());
        let input = RoomInput {
            name: r.name.clone(),
            icon: r.icon.clone(),
            sort_order: Some(r.sort_order),
        };
        checks.nest(&format!("rooms.{i}"), &r.name, rooms::validate(&input))?;
        if !names.insert(r.name.clone()) {
            checks.error(
                format!("rooms.{i}.name"),
                format!("« {} » : nom déjà utilisé dans le fichier", r.name),
            );
        }
        // Une pièce existante absente du fichier est conservée en fusion.
        let taken = current
            .rooms
            .iter()
            .any(|(id, name)| *name == r.name && *id != r.id && !ids.contains(id));
        if mode == ImportMode::Merge && taken {
            checks.error(
                format!("rooms.{i}.name"),
                format!(
                    "« {} » : une autre pièce porte déjà ce nom (choisissez le mode « Remplacer » ou renommez-la)",
                    r.name
                ),
            );
        }
    }
    Ok(())
}

fn check_devices(
    devices: &mut [DeviceEntry],
    current: &Current,
    final_rooms: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<()> {
    checks.unique_ids("devices", devices.iter().map(|d| d.id));
    let mut binding_ids = HashSet::new();
    for (i, d) in devices.iter_mut().enumerate() {
        d.name = d.name.trim().to_string();
        let prefix = format!("devices.{i}");
        let input = DeviceInput {
            name: d.name.clone(),
            room_id: d.room_id,
            kind: d.kind.clone(),
            enabled: d.enabled,
            capabilities: Some(d.capabilities.clone()),
            config: Some(d.config.clone()),
        };
        checks.nest(&prefix, &d.name, devices::validate_device(&input))?;
        for value in [&mut d.capabilities, &mut d.config] {
            if !value.is_object() {
                *value = json!({});
            }
        }
        if current.device_meta.get(&d.id).is_some_and(|(kind, _)| *kind != d.kind) {
            checks.error(
                format!("{prefix}.kind"),
                format!(
                    "« {} » : le type d'un équipement existant ne peut pas être modifié",
                    d.name
                ),
            );
        }
        if let Some(room) = d.room_id.filter(|r| !final_rooms.contains(r)) {
            checks.warnings.push(format!(
                "Équipement « {} » : pièce introuvable ({room}), importé sans pièce.",
                d.name
            ));
            d.room_id = None;
        }
        for (j, b) in d.bindings.iter_mut().enumerate() {
            let field = format!("{prefix}.bindings.{j}");
            if !binding_ids.insert(b.id) {
                checks.error(
                    format!("{field}.id"),
                    format!("identifiant de liaison en double : {}", b.id),
                );
            }
            b.topic = b.topic.trim().to_string();
            let decoder: DecoderConfig = match serde_json::from_value(b.decoder.clone()) {
                Ok(dec) => dec,
                Err(e) => {
                    checks.error(
                        format!("{field}.decoder"),
                        format!("« {} » : décodeur illisible : {e}", d.name),
                    );
                    continue;
                }
            };
            let input = BindingInput {
                topic: b.topic.clone(),
                include_subtopics: b.include_subtopics,
                enabled: b.enabled,
                decoder: decoder.clone(),
                stale_after_seconds: b.stale_after_seconds,
                offline_after_seconds: b.offline_after_seconds,
            };
            checks.nest(&field, &d.name, devices::validate_binding(&input))?;
            let stale = b.stale_after_seconds.unwrap_or(7200);
            b.stale_after_seconds = Some(stale);
            b.offline_after_seconds = Some(b.offline_after_seconds.unwrap_or(stale * 3));
            b.decoder = serde_json::to_value(&decoder).map_err(anyhow::Error::from)?;
        }
    }
    Ok(())
}

async fn check_cameras(
    state: &AppState,
    cams: &mut [CameraEntry],
    final_rooms: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<Vec<(Uuid, Credentials)>> {
    checks.unique_ids("cameras", cams.iter().map(|c| c.id));
    let mut credentials = Vec::new();
    for (i, c) in cams.iter_mut().enumerate() {
        c.name = c.name.trim().to_string();
        c.location = c
            .location
            .take()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty());
        if let Some(room) = c.room_id.filter(|r| !final_rooms.contains(r)) {
            checks.warnings.push(format!(
                "Caméra « {} » : pièce introuvable ({room}), importée sans pièce.",
                c.name
            ));
            c.room_id = None;
        }
        let input = CameraInput {
            name: c.name.clone(),
            location: c.location.clone(),
            room_id: c.room_id,
            stream_url: c.stream_url.clone(),
            substream_url: c.substream_url.clone(),
            enabled: c.enabled,
            protocol: c.protocol.clone(),
            transcode: c.transcode.clone(),
            always_on: c.always_on,
            sort_order: Some(c.sort_order),
            onvif_enabled: c.onvif_enabled,
            onvif_port: c.onvif_port,
            motion_detection: c.motion_detection,
            motion_sensitivity: c.motion_sensitivity,
            username: None,
            password: None,
            clear_credentials: false,
        };
        match cameras::validate_input(input, &state.network).await {
            Ok(valid) => {
                c.stream_url = valid.stream_url;
                c.substream_url = valid.substream_url;
                if let Some((username, password)) = valid.credentials {
                    credentials.push((c.id, Credentials { username, password }));
                }
            }
            Err(e) => {
                let name = c.name.clone();
                checks.nest(&format!("cameras.{i}"), &name, Err(e))?;
            }
        }
    }
    Ok(credentials)
}

fn check_alert_rules(
    rules: &mut Vec<AlertRuleEntry>,
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<()> {
    checks.unique_ids("alert_rules", rules.iter().map(|r| r.id));
    for (i, r) in rules.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        let input = AlertRuleInput {
            name: r.name.clone(),
            kind: r.kind.clone(),
            enabled: r.enabled,
            device_id: r.device_id,
            camera_id: r.camera_id,
            threshold: r.threshold,
            measurement_kind: r.measurement_kind.clone(),
            hysteresis: r.hysteresis,
            delay_seconds: r.delay_seconds,
            severity: r.severity.clone(),
            renotify_after_seconds: r.renotify_after_seconds,
        };
        checks.nest(&format!("alert_rules.{i}"), &r.name, alerts::validate_rule(&input))?;
    }
    // Une règle limitée à un équipement ou une caméra absents n'est pas
    // élargie à tous : elle est écartée.
    rules.retain(|r| {
        let missing = r.device_id.is_some_and(|id| !final_devices.contains(&id))
            || r.camera_id.is_some_and(|id| !final_cameras.contains(&id));
        if missing {
            checks.warnings.push(format!(
                "Règle d'alerte « {} » écartée : équipement ou caméra introuvable.",
                r.name
            ));
        }
        !missing
    });
    Ok(())
}

fn check_automations(rules: &mut [AutomationEntry], ctx: &ValidationContext, checks: &mut Checks) {
    checks.unique_ids("automations", rules.iter().map(|r| r.id));
    for (i, r) in rules.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        r.description = r
            .description
            .take()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let prefix = format!("automations.{i}");
        let fields = automation::validate_fields(&r.name, r.description.as_deref(), r.min_interval_seconds);
        checks.nest_fields(&prefix, &r.name, fields);
        let definition: Definition = match serde_json::from_value(r.definition.clone()) {
            Ok(def) => def,
            Err(e) => {
                checks.error(
                    format!("{prefix}.definition"),
                    format!("« {} » : définition illisible : {e}", r.name),
                );
                continue;
            }
        };
        // Équipement ou caméra introuvable : importé désactivé, à corriger.
        if let Some(problem) = automation::validate_definition(&definition, ctx).first() {
            checks.warnings.push(format!(
                "Scénario « {} » importé désactivé : {} ({}).",
                r.name, problem.message, problem.field
            ));
            r.enabled = false;
        }
        r.definition = serde_json::to_value(&definition).unwrap_or(Value::Null);
    }
}

fn check_floor_plans(
    plans: &mut [FloorPlanEntry],
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<HashMap<Uuid, (&'static str, Vec<u8>)>> {
    checks.unique_ids("floor_plans", plans.iter().map(|p| p.id));
    let known: HashSet<(ItemKind, Uuid)> = final_devices
        .iter()
        .map(|id| (ItemKind::Device, *id))
        .chain(final_cameras.iter().map(|id| (ItemKind::Camera, *id)))
        .collect();
    let mut images = HashMap::new();
    for (i, p) in plans.iter_mut().enumerate() {
        p.name = p.name.trim().to_string();
        let prefix = format!("floor_plans.{i}");
        let before = p.items.len();
        p.items.retain(|item| known.contains(&(item.kind, item.id)));
        if p.items.len() < before {
            checks.warnings.push(format!(
                "Plan « {} » : {} élément(s) introuvable(s) retiré(s).",
                p.name,
                before - p.items.len()
            ));
        }
        let input = PlanInput {
            name: p.name.clone(),
            sort_order: Some(p.sort_order),
            items: Some(p.items.clone()),
        };
        checks.nest(&prefix, &p.name, floor_plans::validate(&input, &known))?;
        if let Some(image) = &p.image {
            let field = format!("{prefix}.image");
            let Some(bytes) = crypto::base64_decode(&image.data) else {
                checks.error(field, format!("« {} » : image illisible (Base64 attendu)", p.name));
                continue;
            };
            if bytes.len() > floor_plans::MAX_IMAGE_BYTES {
                checks.error(field, format!("« {} » : image trop volumineuse", p.name));
                continue;
            }
            match floor_plans::sniff_image(&bytes) {
                Some(content_type) => {
                    images.insert(p.id, (content_type, bytes));
                }
                None => checks.error(field, format!("« {} » : format d'image non pris en charge", p.name)),
            }
        }
    }
    Ok(images)
}

fn check_discovery(keys: &mut Vec<String>, checks: &mut Checks) {
    for (i, key) in keys.iter().enumerate() {
        if key.len() != 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
            checks.error(format!("discovery_ignored.{i}"), "clé de découverte invalide");
        }
    }
    keys.sort();
    keys.dedup();
}

fn open_secrets(
    sealed: &Value,
    passphrase: &str,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> Option<SecretBundle> {
    let Ok(sealed) = serde_json::from_value::<Sealed>(sealed.clone()) else {
        checks.error("secrets", "données chiffrées illisibles");
        return None;
    };
    let plaintext = match crypto::open_with_passphrase(&sealed, passphrase, SECRETS_CONTEXT) {
        Ok(p) => p,
        Err(e) => {
            checks.error("passphrase", e);
            return None;
        }
    };
    let Ok(mut bundle) = serde_json::from_slice::<SecretBundle>(&plaintext) else {
        checks.error("secrets", "contenu chiffré illisible");
        return None;
    };
    let printable = |s: &str, max: usize| !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control);
    if bundle.mqtt_password.as_deref().is_some_and(|p| !printable(p, 256)) {
        checks.error("secrets.mqtt_password", "mot de passe MQTT invalide");
    }
    if bundle.push_token.as_deref().is_some_and(|t| !printable(t, 512)) {
        checks.error("secrets.push_token", "jeton des notifications push invalide");
    }
    for (id, creds) in &bundle.cameras {
        if !printable(&creds.username, 128) || creds.password.as_deref().is_some_and(|p| p.chars().count() > 256) {
            checks.error(format!("secrets.cameras.{id}"), "identifiants de caméra invalides");
        }
    }
    let before = bundle.cameras.len();
    bundle.cameras.retain(|id, _| final_cameras.contains(id));
    if bundle.cameras.len() < before {
        checks.warnings.push(format!(
            "{} identifiant(s) de caméra sans caméra correspondante : ignoré(s).",
            before - bundle.cameras.len()
        ));
    }
    Some(bundle)
}

// ---------------------------------------------------------------------------
// Application (une seule transaction)
// ---------------------------------------------------------------------------

/// Supprime les lignes de `table` absentes de `ids` (mode remplacement).
async fn delete_missing(
    tx: &mut Transaction<'_, Postgres>,
    table: &'static str,
    ids: Vec<Uuid>,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(&format!("DELETE FROM {table} WHERE NOT (id = ANY($1)) RETURNING id"))
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
}

fn ids<T>(items: &Option<Vec<T>>, id: impl Fn(&T) -> Uuid) -> Option<Vec<Uuid>> {
    items.as_ref().map(|v| v.iter().map(id).collect())
}

/// Applique l'import ; renvoie les caméras supprimées.
async fn apply(state: &AppState, plan: &Plan, mode: ImportMode) -> AppResult<Vec<Uuid>> {
    let mut tx = state.db.begin().await?;
    let mut deleted_cameras = Vec::new();

    // Suppressions, des éléments dépendants vers les éléments de base.
    if mode == ImportMode::Replace {
        if let Some(keep) = ids(&plan.floor_plans, |p| p.id) {
            delete_missing(&mut tx, "floor_plans", keep).await?;
        }
        if let Some(keep) = ids(&plan.automations, |a| a.id) {
            delete_missing(&mut tx, "automation_rules", keep).await?;
        }
        if let Some(keep) = ids(&plan.alert_rules, |r| r.id) {
            delete_missing(&mut tx, "alert_rules", keep).await?;
        }
        if let Some(keep) = ids(&plan.cameras, |c| c.id) {
            deleted_cameras = delete_missing(&mut tx, "cameras", keep).await?;
            for id in &deleted_cameras {
                crypto::delete_secret(&mut *tx, &cameras::secret_key(*id)).await?;
            }
        }
        if let Some(keep) = ids(&plan.devices, |d| d.id) {
            delete_missing(&mut tx, "devices", keep).await?;
        }
        if let Some(keep) = ids(&plan.rooms, |r| r.id) {
            delete_missing(&mut tx, "rooms", keep).await?;
        }
        if let Some(keep) = &plan.discovery_ignored {
            sqlx::query("DELETE FROM discovery_ignored WHERE NOT (key = ANY($1))")
                .bind(keep)
                .execute(&mut *tx)
                .await?;
        }
    }

    if let Some(rooms) = &plan.rooms {
        // Noms provisoires : deux pièces peuvent échanger leurs noms.
        sqlx::query("UPDATE rooms SET name = id::text WHERE id = ANY($1)")
            .bind(rooms.iter().map(|r| r.id).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        for r in rooms {
            sqlx::query(
                "INSERT INTO rooms (id, name, icon, sort_order) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, icon = EXCLUDED.icon,
                    sort_order = EXCLUDED.sort_order, updated_at = now()",
            )
            .bind(r.id)
            .bind(&r.name)
            .bind(&r.icon)
            .bind(r.sort_order)
            .execute(&mut *tx)
            .await?;
        }
    }

    for d in plan.devices.iter().flatten() {
        // Le type n'est jamais modifié (vérifié à la validation).
        sqlx::query(
            "INSERT INTO devices (id, room_id, name, kind, enabled, capabilities, config) VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET room_id = EXCLUDED.room_id, name = EXCLUDED.name, enabled = EXCLUDED.enabled,
                capabilities = EXCLUDED.capabilities, config = EXCLUDED.config, updated_at = now()",
        )
        .bind(d.id)
        .bind(d.room_id)
        .bind(&d.name)
        .bind(&d.kind)
        .bind(d.enabled)
        .bind(&d.capabilities)
        .bind(&d.config)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM mqtt_bindings WHERE device_id = $1 AND NOT (id = ANY($2))")
            .bind(d.id)
            .bind(d.bindings.iter().map(|b| b.id).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        for b in &d.bindings {
            sqlx::query(
                "INSERT INTO mqtt_bindings (id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (id) DO UPDATE SET device_id = EXCLUDED.device_id, topic = EXCLUDED.topic,
                    include_subtopics = EXCLUDED.include_subtopics, enabled = EXCLUDED.enabled, decoder = EXCLUDED.decoder,
                    stale_after_seconds = EXCLUDED.stale_after_seconds, offline_after_seconds = EXCLUDED.offline_after_seconds,
                    updated_at = now()",
            )
            .bind(b.id)
            .bind(d.id)
            .bind(&b.topic)
            .bind(b.include_subtopics)
            .bind(b.enabled)
            .bind(&b.decoder)
            .bind(b.stale_after_seconds)
            .bind(b.offline_after_seconds)
            .execute(&mut *tx)
            .await?;
        }
    }

    for c in plan.cameras.iter().flatten() {
        sqlx::query(
            "INSERT INTO cameras (id, name, location, room_id, stream_url, substream_url, enabled, protocol, transcode,
                always_on, sort_order, path_name, onvif_enabled, onvif_port, motion_detection, motion_sensitivity)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, location = EXCLUDED.location, room_id = EXCLUDED.room_id,
                stream_url = EXCLUDED.stream_url, substream_url = EXCLUDED.substream_url, enabled = EXCLUDED.enabled,
                protocol = EXCLUDED.protocol, transcode = EXCLUDED.transcode, always_on = EXCLUDED.always_on,
                sort_order = EXCLUDED.sort_order, onvif_enabled = EXCLUDED.onvif_enabled, onvif_port = EXCLUDED.onvif_port,
                motion_detection = EXCLUDED.motion_detection, motion_sensitivity = EXCLUDED.motion_sensitivity,
                updated_at = now()",
        )
        .bind(c.id)
        .bind(&c.name)
        .bind(&c.location)
        .bind(c.room_id)
        .bind(&c.stream_url)
        .bind(&c.substream_url)
        .bind(c.enabled)
        .bind(&c.protocol)
        .bind(&c.transcode)
        .bind(c.always_on)
        .bind(c.sort_order)
        .bind(cameras::path_name_for(c.id))
        .bind(c.onvif_enabled)
        .bind(c.onvif_port)
        .bind(c.motion_detection)
        .bind(c.motion_sensitivity)
        .execute(&mut *tx)
        .await?;
    }

    for r in plan.alert_rules.iter().flatten() {
        sqlx::query(
            "INSERT INTO alert_rules (id, name, kind, enabled, device_id, camera_id, threshold, measurement_kind, hysteresis,
                delay_seconds, severity, renotify_after_seconds)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, kind = EXCLUDED.kind, enabled = EXCLUDED.enabled,
                device_id = EXCLUDED.device_id, camera_id = EXCLUDED.camera_id, threshold = EXCLUDED.threshold,
                measurement_kind = EXCLUDED.measurement_kind, hysteresis = EXCLUDED.hysteresis,
                delay_seconds = EXCLUDED.delay_seconds, severity = EXCLUDED.severity,
                renotify_after_seconds = EXCLUDED.renotify_after_seconds, updated_at = now()",
        )
        .bind(r.id)
        .bind(&r.name)
        .bind(&r.kind)
        .bind(r.enabled)
        .bind(r.device_id)
        .bind(r.camera_id)
        .bind(r.threshold)
        .bind(&r.measurement_kind)
        .bind(r.hysteresis.filter(|h| *h > 0.0))
        .bind(r.delay_seconds)
        .bind(&r.severity)
        .bind(r.renotify_after_seconds)
        .execute(&mut *tx)
        .await?;
    }

    for a in plan.automations.iter().flatten() {
        sqlx::query(
            "INSERT INTO automation_rules (id, name, description, enabled, definition, min_interval_seconds)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description,
                enabled = EXCLUDED.enabled, definition = EXCLUDED.definition,
                min_interval_seconds = EXCLUDED.min_interval_seconds, updated_at = now()",
        )
        .bind(a.id)
        .bind(&a.name)
        .bind(&a.description)
        .bind(a.enabled)
        .bind(&a.definition)
        .bind(a.min_interval_seconds)
        .execute(&mut *tx)
        .await?;
    }

    for p in plan.floor_plans.iter().flatten() {
        let image = plan.images.get(&p.id);
        sqlx::query(
            "INSERT INTO floor_plans (id, name, sort_order, items, image, image_type) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, sort_order = EXCLUDED.sort_order, items = EXCLUDED.items,
                image = EXCLUDED.image, image_type = EXCLUDED.image_type, updated_at = now()",
        )
        .bind(p.id)
        .bind(&p.name)
        .bind(p.sort_order)
        .bind(Json(&p.items))
        .bind(image.map(|(_, bytes)| bytes.as_slice()))
        .bind(image.map(|(content_type, _)| *content_type))
        .execute(&mut *tx)
        .await?;
    }

    for key in plan.discovery_ignored.iter().flatten() {
        sqlx::query("INSERT INTO discovery_ignored (key) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(key)
            .execute(&mut *tx)
            .await?;
    }

    if let Some((next, sections)) = &plan.settings {
        for section in sections {
            sqlx::query(
                "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
                 ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
            )
            .bind(section.as_str())
            .bind(section_value(next, *section))
            .execute(&mut *tx)
            .await?;
        }
    }

    // Identifiants des URL, puis ceux du fichier (prioritaires).
    for (id, creds) in &plan.url_credentials {
        let json = serde_json::to_string(creds).map_err(anyhow::Error::from)?;
        crypto::put_secret(&mut *tx, &state.crypto, &cameras::secret_key(*id), &json).await?;
    }
    if let Some(bundle) = &plan.secrets {
        if let Some(password) = &bundle.mqtt_password {
            crypto::put_secret(&mut *tx, &state.crypto, PASSWORD_SECRET_KEY, password).await?;
        }
        if let Some(token) = &bundle.push_token {
            crypto::put_secret(&mut *tx, &state.crypto, push::TOKEN_SECRET_KEY, token).await?;
        }
        for (id, creds) in &bundle.cameras {
            let json = serde_json::to_string(creds).map_err(anyhow::Error::from)?;
            crypto::put_secret(&mut *tx, &state.crypto, &cameras::secret_key(*id), &json).await?;
        }
    }

    tx.commit().await?;
    Ok(deleted_cameras)
}

/// Prévient les services et l'interface des changements appliqués.
async fn after_apply(state: &AppState, plan: &Plan, deleted_cameras: &[Uuid]) -> AppResult<()> {
    if let Some((next, _)) = &plan.settings {
        state.settings.replace_stored(next.clone());
    }
    state.reload_registries().await?;
    state.automation.request_reload();
    for id in deleted_cameras {
        state.cameras.remove_status(*id);
    }
    state.cameras.request_sync();
    state.discovery.load_ignored(&state.db).await?;
    if plan.secrets.as_ref().is_some_and(|s| s.mqtt_password.is_some()) {
        state.mqtt.request_reconfigure();
    }
    let touched = [
        ("settings", plan.settings.is_some()),
        ("rooms", plan.rooms.is_some()),
        ("devices", plan.devices.is_some()),
        ("bindings", plan.devices.is_some()),
        ("cameras", plan.cameras.is_some()),
        ("alert_rules", plan.alert_rules.is_some()),
        ("automations", plan.automations.is_some()),
        ("floor_plans", plan.floor_plans.is_some()),
    ];
    for (entity, _) in touched.into_iter().filter(|(_, t)| *t) {
        state.hub.publish("config_changed", &json!({ "entity": entity }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn sections_are_parsed_entry_by_entry() {
        let mut checks = Checks::default();
        let file = map(json!({
            "rooms": [
                { "id": Uuid::new_v4(), "name": "Salon" },
                { "name": "Sans identifiant" }
            ],
            "devices": "pas une liste"
        }));
        let rooms: Vec<RoomEntry> = parse_list(&file, "rooms", &mut checks).unwrap();
        assert_eq!(rooms.len(), 1);
        assert!(parse_list::<DeviceEntry>(&file, "devices", &mut checks).is_none());
        assert!(
            parse_list::<CameraEntry>(&file, "cameras", &mut checks).is_none(),
            "section absente"
        );
        let fields: Vec<&str> = checks.errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["rooms.1", "devices"]);
        assert!(checks.errors[0].message.contains("Sans identifiant"));
    }

    #[test]
    fn final_ids_depend_on_the_mode() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let current: HashMap<Uuid, String> = [(a, "A".into()), (b, "B".into())].into();
        let incoming = [b, c];
        assert_eq!(
            final_ids(&current, Some(incoming.iter()), ImportMode::Replace),
            [b, c].into()
        );
        assert_eq!(
            final_ids(&current, Some(incoming.iter()), ImportMode::Merge),
            [a, b, c].into()
        );
        assert_eq!(
            final_ids(&current, None::<std::slice::Iter<Uuid>>, ImportMode::Replace),
            [a, b].into()
        );

        let replace = summarize(&current, incoming.iter(), ImportMode::Replace);
        assert_eq!((replace.created, replace.updated, replace.deleted), (1, 1, 1));
        assert_eq!(replace.deleted_names, ["A"]);
        let merge = summarize(&current, incoming.iter(), ImportMode::Merge);
        assert_eq!((merge.created, merge.updated, merge.deleted), (1, 1, 0));
    }

    #[test]
    fn duplicate_ids_are_reported() {
        let mut checks = Checks::default();
        let id = Uuid::new_v4();
        checks.unique_ids("rooms", [id, Uuid::new_v4(), id].into_iter());
        assert_eq!(checks.errors.len(), 1);
        assert_eq!(checks.errors[0].field, "rooms.2.id");
    }

    #[test]
    fn automations_with_missing_devices_are_disabled() {
        let mut checks = Checks::default();
        let ctx = ValidationContext::default();
        let mut rules = vec![AutomationEntry {
            id: Uuid::new_v4(),
            name: "Alerte froid".into(),
            description: None,
            enabled: true,
            definition: json!({
                "trigger": { "type": "measurement", "device_id": Uuid::new_v4(), "kind": "temperature", "op": "<", "value": 17.0 },
                "actions": [ { "type": "log_event", "message": "froid" } ]
            }),
            min_interval_seconds: 300,
        }];
        check_automations(&mut rules, &ctx, &mut checks);
        assert!(checks.errors.is_empty(), "{:?}", checks.errors);
        assert!(!rules[0].enabled);
        assert_eq!(checks.warnings.len(), 1);
        assert!(checks.warnings[0].contains("Alerte froid"));
    }

    #[test]
    fn plan_images_are_checked_and_missing_items_removed() {
        let mut checks = Checks::default();
        let sensor = Uuid::new_v4();
        let png = crypto::base64(b"\x89PNG\r\n\x1a\n0000");
        let mut plans = vec![
            FloorPlanEntry {
                id: Uuid::new_v4(),
                name: "Rez-de-chaussée".into(),
                sort_order: 0,
                items: vec![
                    PlanItem {
                        kind: ItemKind::Device,
                        id: sensor,
                        x: 0.5,
                        y: 0.5,
                    },
                    PlanItem {
                        kind: ItemKind::Camera,
                        id: Uuid::new_v4(),
                        x: 0.1,
                        y: 0.1,
                    },
                ],
                image: Some(PlanImage {
                    content_type: "image/png".into(),
                    data: png,
                }),
            },
            FloorPlanEntry {
                id: Uuid::new_v4(),
                name: "Étage".into(),
                sort_order: 1,
                items: Vec::new(),
                image: Some(PlanImage {
                    content_type: "image/png".into(),
                    data: crypto::base64(b"<svg></svg>"),
                }),
            },
        ];
        let images = check_floor_plans(&mut plans, &[sensor].into(), &HashSet::new(), &mut checks).unwrap();
        assert_eq!(plans[0].items.len(), 1, "caméra inconnue retirée");
        assert_eq!(images.get(&plans[0].id).map(|(t, _)| *t), Some("image/png"));
        assert_eq!(checks.errors.len(), 1);
        assert_eq!(checks.errors[0].field, "floor_plans.1.image");
        assert_eq!(checks.warnings.len(), 1);
    }
}
