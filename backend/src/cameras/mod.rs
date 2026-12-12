//! Caméras IP : configuration, synchronisation avec MediaMTX et surveillance.
//!
//! Les URL RTSP sont stockées sans identifiants ; ceux-ci sont chiffrés
//! (table `secrets`, clé `camera:<id>`) et ne sont transmis qu'à la passerelle
//! vidéo, jamais au navigateur ni aux journaux.

pub mod detection;
pub mod mediamtx;
pub mod motion;
pub mod onvif;
pub mod playback;
pub mod probe;
pub mod recording;
pub mod saved;
pub mod shelly;
pub mod sound;
pub mod timeline;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use self::{
    detection::{CameraActivity, CameraEvent},
    mediamtx::{MediaMtxClient, PathState, RecordingSpec, Transcode, build_path_specs, conf_matches},
    motion::Frame,
    recording::ActiveRecording,
};
use crate::{
    crypto,
    error::{AppError, AppResult, Validator},
    events::{Category, NewEvent, Severity},
    netguard::{NetworkPolicy, parse_stream_url, with_credentials},
    state::AppState,
};

pub const PROTOCOLS: [&str; 3] = ["auto", "webrtc", "hls"];
pub const TRANSCODES: [&str; 3] = ["none", "h264_720p", "h264_1080p"];

/// Codecs vidéo que les navigateurs courants savent décoder en WebRTC/HLS.
/// Tout autre codec vidéo (H.265, MJPEG…) exige un transcodage côté passerelle.
const BROWSER_VIDEO_CODECS: [&str; 4] = ["H264", "VP8", "VP9", "AV1"];

/// Transcodage à appliquer automatiquement selon les codecs sondés sur la
/// caméra : H.264 1080p si le flux vidéo utilise un codec non décodable par
/// les navigateurs (le son est alors converti aussi) ; sinon conversion du
/// seul son s'il n'est pas transmissible en WebRTC (AAC : lecteur muet) ;
/// sinon aucun.
fn auto_transcode_for(probed: &[String]) -> Transcode {
    match probed.iter().find(|c| mediamtx::is_video_codec(c)) {
        Some(c) if !BROWSER_VIDEO_CODECS.contains(&c.to_ascii_uppercase().as_str()) => Transcode::H264p1080,
        _ if probed.iter().any(|c| mediamtx::is_webrtc_incompatible_audio(c)) => Transcode::Audio,
        _ => Transcode::None,
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct CameraRow {
    pub id: Uuid,
    pub name: String,
    pub location: Option<String>,
    pub room_id: Option<Uuid>,
    pub stream_url: String,
    pub substream_url: Option<String>,
    pub enabled: bool,
    pub protocol: String,
    pub transcode: String,
    pub always_on: bool,
    pub sort_order: i32,
    pub path_name: String,
    pub onvif_enabled: bool,
    pub onvif_port: i32,
    pub motion_detection: bool,
    pub motion_sensitivity: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CameraState {
    Unknown,
    Online,
    Unreachable,
    Disabled,
}

#[derive(Debug, Clone, Serialize)]
pub struct CameraStatus {
    pub state: CameraState,
    pub reachable: Option<bool>,
    pub last_check_at: Option<DateTime<Utc>>,
    pub last_reachable_at: Option<DateTime<Utc>>,
    /// Flux actif dans la passerelle (faux en veille « à la demande »).
    pub gateway_ready: bool,
    /// Codecs servis au navigateur (H.264 après transcodage).
    pub tracks: Vec<String>,
    /// Codecs émis par la caméra.
    pub source_tracks: Vec<String>,
    pub readers: usize,
    pub message: Option<String>,
    /// Fin prévue de l'enregistrement en cours.
    pub recording_until: Option<DateTime<Utc>>,
    /// Détection ONVIF ou par analyse de l'image (absente si désactivée).
    pub activity: Option<CameraActivity>,
}

impl Default for CameraStatus {
    fn default() -> Self {
        Self {
            state: CameraState::Unknown,
            reachable: None,
            last_check_at: None,
            last_reachable_at: None,
            gateway_ready: false,
            tracks: Vec::new(),
            source_tracks: Vec::new(),
            readers: 0,
            message: None,
            recording_until: None,
            activity: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct GatewayStatus {
    pub enabled: bool,
    pub reachable: bool,
    pub version: Option<String>,
    pub last_check_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_sync_at: Option<DateTime<Utc>>,
    pub managed_paths: usize,
}

/// Vue renvoyée par l'API. Les URL ne sont incluses que pour les administrateurs.
#[derive(Debug, Clone, Serialize)]
pub struct CameraView {
    pub id: Uuid,
    pub name: String,
    pub location: Option<String>,
    pub room_id: Option<Uuid>,
    pub enabled: bool,
    pub protocol: String,
    pub transcode: String,
    pub always_on: bool,
    pub sort_order: i32,
    pub path_name: String,
    pub sub_path_name: Option<String>,
    pub onvif_enabled: bool,
    pub onvif_port: i32,
    pub motion_detection: bool,
    pub motion_sensitivity: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub substream_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_credentials: Option<bool>,
    pub status: CameraStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CameraInput {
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
    pub sort_order: Option<i32>,
    /// Événements ONVIF (mouvement, personne) et photo instantanée.
    #[serde(default)]
    pub onvif_enabled: bool,
    #[serde(default = "default_onvif_port")]
    pub onvif_port: i32,
    /// Détection de mouvement par analyse de l'image (caméras sans ONVIF).
    #[serde(default)]
    pub motion_detection: bool,
    #[serde(default = "default_motion_sensitivity")]
    pub motion_sensitivity: i32,
    /// Identifiants explicites (prioritaires sur ceux contenus dans l'URL).
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub clear_credentials: bool,
}

fn default_true() -> bool {
    true
}
fn default_protocol() -> String {
    "auto".into()
}
fn default_transcode() -> String {
    "none".into()
}
fn default_onvif_port() -> i32 {
    i32::from(onvif::DEFAULT_PORT)
}
fn default_motion_sensitivity() -> i32 {
    motion::DEFAULT_SENSITIVITY
}

/// Identifiants d'une caméra, tels que chiffrés dans la table `secrets`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Credentials {
    pub(crate) username: String,
    pub(crate) password: Option<String>,
}

pub fn secret_key(camera_id: Uuid) -> String {
    format!("camera:{camera_id}")
}

pub fn path_name_for(id: Uuid) -> String {
    format!("cam-{}", &id.simple().to_string()[..12])
}

/// Entrée validée et normalisée (URL sans identifiants).
pub struct ValidatedCamera {
    pub input: CameraInput,
    pub stream_url: String,
    pub substream_url: Option<String>,
    pub credentials: Option<(String, Option<String>)>,
}

pub async fn validate_input(input: CameraInput, network: &NetworkPolicy) -> AppResult<ValidatedCamera> {
    let mut v = Validator::new();
    v.name("name", &input.name, 80);
    if let Some(loc) = &input.location {
        v.check(loc.chars().count() <= 120, "location", "120 caractères maximum");
    }
    v.check(
        PROTOCOLS.contains(&input.protocol.as_str()),
        "protocol",
        "mode de diffusion inconnu (auto, webrtc, hls)",
    );
    v.check(
        TRANSCODES.contains(&input.transcode.as_str()),
        "transcode",
        "transcodage inconnu",
    );
    v.check(
        (1..=65535).contains(&input.onvif_port),
        "onvif_port",
        "port de 1 à 65535",
    );
    v.check(
        (1..=100).contains(&input.motion_sensitivity),
        "motion_sensitivity",
        "sensibilité de 1 à 100",
    );
    v.check(
        !(input.motion_detection && input.onvif_enabled),
        "motion_detection",
        "inutile avec la détection ONVIF, qui signale déjà les mouvements",
    );
    if let Some(user) = &input.username {
        v.check(user.chars().count() <= 128, "username", "128 caractères maximum");
    }
    if let Some(pass) = &input.password {
        v.check(pass.chars().count() <= 256, "password", "256 caractères maximum");
    }

    let main = match parse_stream_url(&input.stream_url) {
        Ok(p) => Some(p),
        Err(e) => {
            v.add("stream_url", e);
            None
        }
    };
    let sub = match input.substream_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(url) => match parse_stream_url(url) {
            Ok(p) => Some(p),
            Err(e) => {
                v.add("substream_url", e);
                None
            }
        },
    };
    v.finish()?;
    let main = main.expect("validé");
    network
        .resolve_and_check(&main.host, main.port)
        .await
        .map_err(|e| AppError::field("stream_url", e))?;
    if let Some(sub) = &sub {
        network
            .resolve_and_check(&sub.host, sub.port)
            .await
            .map_err(|e| AppError::field("substream_url", e))?;
    }

    let credentials = match input.username.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(user) => Some((user.to_string(), input.password.clone().filter(|p| !p.is_empty()))),
        None => main.username.clone().map(|u| (u, main.password.clone())),
    };
    Ok(ValidatedCamera {
        stream_url: main.sanitized,
        substream_url: sub.map(|s| s.sanitized),
        credentials,
        input,
    })
}

const SELECT_CAMERA: &str =
    "SELECT id, name, location, room_id, stream_url, substream_url, enabled, protocol, transcode,
    always_on, sort_order, path_name, onvif_enabled, onvif_port, motion_detection, motion_sensitivity,
    created_at, updated_at FROM cameras";

pub async fn list_cameras(db: &PgPool) -> Result<Vec<CameraRow>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_CAMERA} ORDER BY sort_order, name"))
        .fetch_all(db)
        .await
}

pub async fn get_camera(db: &PgPool, id: Uuid) -> Result<Option<CameraRow>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_CAMERA} WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn create_camera(app: &AppState, input: CameraInput) -> AppResult<CameraRow> {
    let valid = validate_input(input, &app.network).await?;
    let id = Uuid::new_v4();
    let i = &valid.input;
    let sort_order = match i.sort_order {
        Some(s) => s,
        None => {
            sqlx::query_scalar::<_, i32>("SELECT COALESCE(max(sort_order), 0) + 1 FROM cameras")
                .fetch_one(&app.db)
                .await?
        }
    };
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "INSERT INTO cameras (id, name, location, room_id, stream_url, substream_url, enabled, protocol, transcode, always_on, sort_order, path_name, onvif_enabled, onvif_port, motion_detection, motion_sensitivity)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(id)
    .bind(i.name.trim())
    .bind(i.location.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(i.room_id)
    .bind(&valid.stream_url)
    .bind(&valid.substream_url)
    .bind(i.enabled)
    .bind(&i.protocol)
    .bind(&i.transcode)
    .bind(i.always_on)
    .bind(sort_order)
    .bind(path_name_for(id))
    .bind(i.onvif_enabled)
    .bind(i.onvif_port)
    .bind(i.motion_detection)
    .bind(i.motion_sensitivity)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if let Some((username, password)) = valid.credentials {
        store_credentials(app, id, Credentials { username, password }).await?;
    }
    get_camera(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("caméra"))
}

pub async fn update_camera(app: &AppState, id: Uuid, input: CameraInput) -> AppResult<CameraRow> {
    get_camera(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("caméra"))?;
    let clear = input.clear_credentials;
    let explicit_user = input
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    let explicit_password = input.password.clone().filter(|p| !p.is_empty());
    let valid = validate_input(input, &app.network).await?;
    let i = &valid.input;
    sqlx::query(
        "UPDATE cameras SET name = $2, location = $3, room_id = $4, stream_url = $5, substream_url = $6, enabled = $7,
            protocol = $8, transcode = $9, always_on = $10, sort_order = COALESCE($11, sort_order),
            onvif_enabled = $12, onvif_port = $13, motion_detection = $14, motion_sensitivity = $15,
            updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(i.name.trim())
    .bind(i.location.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(i.room_id)
    .bind(&valid.stream_url)
    .bind(&valid.substream_url)
    .bind(i.enabled)
    .bind(&i.protocol)
    .bind(&i.transcode)
    .bind(i.always_on)
    .bind(i.sort_order)
    .bind(i.onvif_enabled)
    .bind(i.onvif_port)
    .bind(i.motion_detection)
    .bind(i.motion_sensitivity)
    .execute(&app.db)
    .await?;

    if clear {
        crypto::delete_secret(&app.db, &secret_key(id)).await?;
    } else if let Some(user) = explicit_user {
        // Mot de passe conservé si seul l'identifiant est renvoyé.
        let previous = load_credentials(app, id).await?;
        let password = explicit_password.or_else(|| previous.filter(|c| c.username == user).and_then(|c| c.password));
        store_credentials(
            app,
            id,
            Credentials {
                username: user,
                password,
            },
        )
        .await?;
    } else if let Some((username, password)) = valid.credentials {
        store_credentials(app, id, Credentials { username, password }).await?;
    }
    get_camera(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("caméra"))
}

pub async fn delete_camera(app: &AppState, id: Uuid) -> AppResult<()> {
    let result = sqlx::query("DELETE FROM cameras WHERE id = $1")
        .bind(id)
        .execute(&app.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("caméra"));
    }
    crypto::delete_secret(&app.db, &secret_key(id)).await?;
    app.cameras.remove_status(id);
    Ok(())
}

async fn store_credentials(app: &AppState, id: Uuid, creds: Credentials) -> AppResult<()> {
    let json = serde_json::to_string(&creds).map_err(anyhow::Error::from)?;
    crypto::put_secret(&app.db, &app.crypto, &secret_key(id), &json).await?;
    Ok(())
}

async fn load_credentials(app: &AppState, id: Uuid) -> AppResult<Option<Credentials>> {
    let raw = crypto::get_secret(&app.db, &app.crypto, &secret_key(id)).await?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Identifiants déchiffrés (usage interne : passerelle vidéo et ONVIF).
pub(crate) async fn camera_credentials(app: &AppState, id: Uuid) -> AppResult<Option<(String, Option<String>)>> {
    Ok(load_credentials(app, id).await?.map(|c| (c.username, c.password)))
}

pub async fn has_credentials(db: &PgPool, id: Uuid) -> bool {
    crypto::secret_exists(db, &secret_key(id)).await.unwrap_or(false)
}

/// URL avec identifiants (usage interne : passerelle vidéo uniquement).
async fn source_urls(app: &AppState, cam: &CameraRow) -> Result<(String, Option<String>), String> {
    let creds = load_credentials(app, cam.id)
        .await
        .map_err(|_| "identifiants illisibles".to_string())?;
    let apply = |url: &str| match &creds {
        Some(c) => with_credentials(url, &c.username, c.password.as_deref()),
        None => Ok(url.to_string()),
    };
    Ok((
        apply(&cam.stream_url)?,
        cam.substream_url.as_deref().map(apply).transpose()?,
    ))
}

/// Noms de codecs SDP ramenés à la nomenclature de MediaMTX.
pub fn normalize_codec(codec: &str) -> String {
    match codec.to_ascii_uppercase().as_str() {
        "PCMU" | "PCMA" => "G711".into(),
        "MPEG4-GENERIC" | "MP4A-LATM" => "MPEG4Audio".into(),
        "OPUS" => "Opus".into(),
        other => other.to_string(),
    }
}

pub fn to_view(cam: &CameraRow, status: CameraStatus, admin: bool, has_credentials: bool) -> CameraView {
    CameraView {
        id: cam.id,
        name: cam.name.clone(),
        location: cam.location.clone(),
        room_id: cam.room_id,
        enabled: cam.enabled,
        protocol: cam.protocol.clone(),
        transcode: cam.transcode.clone(),
        always_on: cam.always_on,
        sort_order: cam.sort_order,
        path_name: cam.path_name.clone(),
        sub_path_name: cam.substream_url.as_ref().map(|_| format!("{}-sub", cam.path_name)),
        onvif_enabled: cam.onvif_enabled,
        onvif_port: cam.onvif_port,
        motion_detection: cam.motion_detection,
        motion_sensitivity: cam.motion_sensitivity,
        stream_url: admin.then(|| cam.stream_url.clone()),
        substream_url: if admin { cam.substream_url.clone() } else { None },
        has_credentials: admin.then_some(has_credentials),
        status,
        created_at: cam.created_at,
        updated_at: cam.updated_at,
    }
}

type ProbeCache = HashMap<Uuid, (std::time::Instant, String, Vec<String>)>;

pub struct CameraService {
    client: Option<MediaMtxClient>,
    statuses: RwLock<HashMap<Uuid, CameraStatus>>,
    /// Codecs annoncés par la caméra (RTSP DESCRIBE), connus même flux en veille.
    probes: RwLock<ProbeCache>,
    /// Dernière décision de transcodage automatique, par caméra (pour ne
    /// journaliser un événement que lors d'un changement).
    auto_transcode: RwLock<HashMap<Uuid, Transcode>>,
    gateway: RwLock<GatewayStatus>,
    sync_requested: Notify,
    /// Enregistrements en cours, par caméra.
    recordings: Mutex<HashMap<Uuid, ActiveRecording>>,
    /// Vidéos des enregistrements terminés, servies avec avance rapide.
    videos: playback::VideoCache,
    /// Une synchronisation des copies des favoris à la fois ([`saved::sync`]).
    saving: tokio::sync::Mutex<()>,
    /// Détection ONVIF, par caméra écoutée.
    activity: RwLock<HashMap<Uuid, CameraActivity>>,
    detection_reload: Notify,
    /// Dernière vignette de détection, par caméra (limitation).
    last_snapshot: Mutex<HashMap<Uuid, Instant>>,
    /// Dernière image analysée, par caméra (détection de mouvement).
    frames: Mutex<HashMap<Uuid, (Instant, Arc<Frame>)>>,
}

impl CameraService {
    pub fn new(client: Option<MediaMtxClient>) -> Self {
        let gateway = GatewayStatus {
            enabled: client.is_some(),
            ..GatewayStatus::default()
        };
        Self {
            client,
            statuses: RwLock::new(HashMap::new()),
            probes: RwLock::new(HashMap::new()),
            auto_transcode: RwLock::new(HashMap::new()),
            gateway: RwLock::new(gateway),
            sync_requested: Notify::new(),
            recordings: Mutex::new(HashMap::new()),
            videos: playback::VideoCache::new(std::env::temp_dir().join("smart-home-videos")),
            saving: tokio::sync::Mutex::new(()),
            activity: RwLock::new(HashMap::new()),
            detection_reload: Notify::new(),
            last_snapshot: Mutex::new(HashMap::new()),
            frames: Mutex::new(HashMap::new()),
        }
    }

    pub fn request_sync(&self) {
        self.sync_requested.notify_one();
        self.detection_reload.notify_one();
    }

    pub fn activity(&self, id: Uuid) -> Option<CameraActivity> {
        self.activity.read().expect("verrou détection").get(&id).cloned()
    }

    /// Modifie l'état de détection d'une caméra (créé au besoin).
    pub fn update_activity<R>(&self, id: Uuid, f: impl FnOnce(&mut CameraActivity) -> R) -> R {
        f(self.activity.write().expect("verrou détection").entry(id).or_default())
    }

    pub fn clear_activity(&self, id: Uuid) {
        self.activity.write().expect("verrou détection").remove(&id);
        self.frames.lock().expect("verrou images").remove(&id);
    }

    pub fn store_frame(&self, id: Uuid, frame: Arc<Frame>) {
        self.frames
            .lock()
            .expect("verrou images")
            .insert(id, (Instant::now(), frame));
    }

    /// Dernière image analysée, si elle date de moins de `max_age`.
    pub fn latest_frame(&self, id: Uuid, max_age: Duration) -> Option<Arc<Frame>> {
        self.frames
            .lock()
            .expect("verrou images")
            .get(&id)
            .filter(|(at, _)| at.elapsed() <= max_age)
            .map(|(_, frame)| frame.clone())
    }

    fn recording_until(&self, id: Uuid) -> Option<DateTime<Utc>> {
        self.recordings
            .lock()
            .expect("verrou enregistrements")
            .get(&id)
            .map(|r| r.until)
    }

    pub fn status(&self, id: Uuid) -> CameraStatus {
        let mut status = self
            .statuses
            .read()
            .expect("verrou caméras")
            .get(&id)
            .cloned()
            .unwrap_or_default();
        status.recording_until = self.recording_until(id);
        status.activity = self.activity(id);
        status
    }

    pub fn statuses(&self) -> HashMap<Uuid, CameraStatus> {
        let mut all = self.statuses.read().expect("verrou caméras").clone();
        for (id, status) in all.iter_mut() {
            status.recording_until = self.recording_until(*id);
            status.activity = self.activity(*id);
        }
        all
    }

    pub fn gateway(&self) -> GatewayStatus {
        self.gateway.read().expect("verrou passerelle").clone()
    }

    /// Codecs de la caméra (cache de 10 minutes, invalidé si l'URL change).
    async fn probed_codecs(&self, id: Uuid, url: &str, host: &str, port: u16) -> Vec<String> {
        if let Some((at, cached_url, codecs)) = self.probes.read().expect("verrou sondes").get(&id) {
            if cached_url == url && at.elapsed() < Duration::from_secs(600) {
                return codecs.clone();
            }
        }
        let result = probe::probe_stream(url, host, port).await;
        let mut codecs: Vec<String> = result.codecs.iter().map(|c| normalize_codec(c)).collect();
        codecs.dedup();
        self.probes
            .write()
            .expect("verrou sondes")
            .insert(id, (std::time::Instant::now(), url.to_string(), codecs.clone()));
        codecs
    }

    pub(crate) fn remove_status(&self, id: Uuid) {
        self.statuses.write().expect("verrou caméras").remove(&id);
    }

    /// Transcodage effectif d'une caméra : celui demandé, sauf si la caméra
    /// publie un codec vidéo que les navigateurs ne savent pas décoder (ex.
    /// H.265) — un transcodage H.264 est alors appliqué automatiquement, pour
    /// que le flux soit lisible quel que soit le navigateur — ou un son que le
    /// WebRTC ne transporte pas (AAC), alors converti seul en Opus.
    pub(crate) async fn effective_transcode(&self, app: &AppState, cam: &CameraRow) -> Transcode {
        let configured = Transcode::parse(&cam.transcode).unwrap_or(Transcode::None);
        // Un flux HTTP est toujours transcodé en H.264 (résolution d'origine
        // par défaut) : inutile de forcer le 1080p.
        if configured != Transcode::None || mediamtx::is_http_source(&cam.stream_url) {
            return configured;
        }
        let decision = match parse_stream_url(&cam.stream_url) {
            Ok(t) => {
                let codecs = self.probed_codecs(cam.id, &t.sanitized, &t.host, t.port).await;
                auto_transcode_for(&codecs)
            }
            Err(_) => Transcode::None,
        };
        let mut decisions = self.auto_transcode.write().expect("verrou transcodage");
        if decisions.get(&cam.id) != Some(&decision) {
            if decision == Transcode::Audio {
                // Rien à corriger côté utilisateur : simple trace.
                tracing::info!(
                    camera = %cam.name,
                    "son non transmissible en WebRTC (AAC) : converti en Opus, image copiée sans réencodage"
                );
            } else if decision != Transcode::None {
                tracing::warn!(
                    camera = %cam.name,
                    "codec du flux non décodable par les navigateurs : transcodage H.264 1080p appliqué automatiquement"
                );
                app.events.emit(NewEvent::new(
                    Category::Camera,
                    Severity::Warning,
                    "cameras",
                    format!(
                        "Caméra « {} » : le flux utilise un codec non décodable par les navigateurs, transcodage H.264 1080p appliqué automatiquement",
                        cam.name
                    ),
                ));
            }
            decisions.insert(cam.id, decision);
        }
        decision
    }
}

/// Aligne la configuration MediaMTX sur les caméras enregistrées.
pub async fn reconcile(app: &AppState, client: &MediaMtxClient) -> Result<usize, String> {
    let cameras = list_cameras(&app.db)
        .await
        .map_err(|e| crate::storage::describe_db_error(&e))?;
    let display = app.settings.get().cameras;
    let hook_token = mediamtx::hook_token(app.config.secret_key.expose());
    let mut desired: BTreeMap<String, Value> = BTreeMap::new();
    for cam in cameras.iter().filter(|c| c.enabled) {
        let transcode = app.cameras.effective_transcode(app, cam).await;
        let recording = display.recording_enabled.then(|| RecordingSpec {
            active: app.cameras.recording_until(cam.id).is_some(),
            retention_days: display.recording_retention_days,
            pre_record_seconds: display.pre_record_seconds,
            callback_url: &app.config.mediamtx.callback_url,
            hook_token: &hook_token,
        });
        match source_urls(app, cam).await {
            Ok((main, sub)) => {
                for spec in build_path_specs(
                    &cam.path_name,
                    &main,
                    sub.as_deref(),
                    transcode,
                    cam.always_on,
                    recording,
                ) {
                    desired.insert(spec.name, spec.conf);
                }
            }
            Err(e) => tracing::warn!(camera = %cam.name, erreur = %e, "caméra ignorée lors de la synchronisation"),
        }
    }
    let existing = client.list_config_paths().await?;
    let existing: BTreeMap<String, Value> = existing
        .into_iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?.to_string();
            name.starts_with("cam-").then_some((name, item))
        })
        .collect();
    for name in existing.keys().filter(|n| !desired.contains_key(*n)) {
        client.delete_path(name).await?;
        tracing::info!(chemin = %name, "chemin vidéo supprimé");
    }
    for (name, conf) in &desired {
        let up_to_date = existing.get(name).is_some_and(|e| conf_matches(e, conf));
        if !up_to_date {
            client.replace_path(name, conf).await?;
            tracing::info!(chemin = %name, "chemin vidéo configuré");
        }
    }
    Ok(desired.len())
}

pub async fn run_camera_monitor(app: AppState, shutdown: CancellationToken) {
    let mut needs_sync = true;
    loop {
        if let Some(client) = app.cameras.client.clone() {
            check_gateway(&app, &client, &mut needs_sync).await;
        }
        let path_states: HashMap<String, PathState> = match &app.cameras.client {
            Some(client) if app.cameras.gateway().reachable => client
                .list_paths()
                .await
                .map(|v| v.into_iter().map(|p| (p.name.clone(), p)).collect())
                .unwrap_or_default(),
            _ => HashMap::new(),
        };
        check_cameras(&app, &path_states).await;

        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(20)) => {}
            _ = app.cameras.sync_requested.notified() => { needs_sync = true; }
            _ = shutdown.cancelled() => return,
        }
    }
}

async fn check_gateway(app: &AppState, client: &MediaMtxClient, needs_sync: &mut bool) {
    let now = Utc::now();
    let was_reachable = app.cameras.gateway().reachable;
    match client.info().await {
        Ok(info) => {
            let version = info.get("version").and_then(Value::as_str).map(str::to_string);
            if !was_reachable {
                *needs_sync = true;
                app.events
                    .info(Category::Camera, "mediamtx", "Passerelle vidéo MediaMTX joignable");
            }
            // Re-synchronise régulièrement : la configuration dynamique de
            // MediaMTX est perdue à chaque redémarrage du conteneur.
            let result = reconcile(app, client).await;
            let mut gw = app.cameras.gateway.write().expect("verrou passerelle");
            gw.reachable = true;
            gw.version = version;
            gw.last_check_at = Some(now);
            match result {
                Ok(count) => {
                    gw.managed_paths = count;
                    gw.last_sync_at = Some(now);
                    gw.last_error = None;
                    *needs_sync = false;
                }
                Err(e) => gw.last_error = Some(e),
            }
        }
        Err(e) => {
            if was_reachable || app.cameras.gateway().last_check_at.is_none() {
                app.events.emit(NewEvent::new(
                    Category::Camera,
                    Severity::Error,
                    "mediamtx",
                    format!("Passerelle vidéo indisponible : {e}"),
                ));
            }
            let mut gw = app.cameras.gateway.write().expect("verrou passerelle");
            gw.reachable = false;
            gw.last_check_at = Some(now);
            gw.last_error = Some(e);
        }
    }
}

async fn check_cameras(app: &AppState, paths: &HashMap<String, PathState>) {
    let cameras = match list_cameras(&app.db).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "lecture des caméras impossible");
            return;
        }
    };
    let now = Utc::now();
    for cam in cameras {
        let previous = app.cameras.status(cam.id);
        let mut status = CameraStatus {
            last_reachable_at: previous.last_reachable_at,
            ..CameraStatus::default()
        };
        status.last_check_at = Some(now);
        if !cam.enabled {
            status.state = CameraState::Disabled;
        } else {
            let target = parse_stream_url(&cam.stream_url).ok();
            let reachable = match &target {
                Some(t) => probe::tcp_reachable(&t.host, t.port, Duration::from_secs(3)).await,
                None => false,
            };
            status.reachable = Some(reachable);
            if reachable {
                status.last_reachable_at = Some(now);
            }
            let http_source = mediamtx::is_http_source(&cam.stream_url);
            let transcoded = http_source || Transcode::parse(&cam.transcode).is_some_and(|t| t != Transcode::None);
            let view = paths.get(&cam.path_name);
            if let Some(p) = view {
                status.gateway_ready = p.ready;
                status.readers = p.readers;
            }
            // Codecs de la caméra : chemin source actif, sinon sonde RTSP (flux en veille).
            let source_path = if transcoded {
                paths.get(&format!("{}-src", cam.path_name))
            } else {
                view
            };
            status.source_tracks = source_path.map(|p| p.tracks.clone()).unwrap_or_default();
            if reachable && status.source_tracks.is_empty() {
                if let Some(t) = &target {
                    status.source_tracks = app.cameras.probed_codecs(cam.id, &t.sanitized, &t.host, t.port).await;
                }
            }
            // Codecs effectivement servis au navigateur.
            status.tracks = match view {
                Some(p) if !p.tracks.is_empty() => p.tracks.clone(),
                _ if transcoded => {
                    let has_audio = status.source_tracks.iter().any(|t| !mediamtx::is_video_codec(t));
                    if has_audio {
                        vec!["H264".into(), "Opus".into()]
                    } else {
                        vec!["H264".into()]
                    }
                }
                _ => status.source_tracks.clone(),
            };
            status.state = if reachable {
                CameraState::Online
            } else {
                CameraState::Unreachable
            };
            status.message = match (&target, reachable) {
                (None, _) => Some("URL invalide".into()),
                (Some(t), false) => Some(format!("caméra injoignable ({}:{})", t.host, t.port)),
                (Some(_), true) if !status.gateway_ready && !cam.always_on => {
                    Some("en veille : flux démarré à la demande".into())
                }
                _ => None,
            };
        }
        match (previous.state, status.state) {
            (CameraState::Online, CameraState::Unreachable) => {
                app.automation.notify_camera(cam.id, &cam.name, CameraEvent::Offline)
            }
            (CameraState::Unreachable, CameraState::Online) => {
                app.automation.notify_camera(cam.id, &cam.name, CameraEvent::Online)
            }
            _ => {}
        }
        if previous.state != status.state && previous.state != CameraState::Unknown {
            match status.state {
                CameraState::Unreachable => app.events.emit(
                    NewEvent::new(
                        Category::Camera,
                        Severity::Warning,
                        "camera",
                        format!("Caméra « {} » injoignable", cam.name),
                    )
                    .camera(cam.id),
                ),
                CameraState::Online => app.events.emit(
                    NewEvent::new(
                        Category::Camera,
                        Severity::Info,
                        "camera",
                        format!("Caméra « {} » de nouveau joignable", cam.name),
                    )
                    .camera(cam.id),
                ),
                _ => {}
            }
        }
        let changed = previous.state != status.state
            || previous.gateway_ready != status.gateway_ready
            || previous.tracks != status.tracks;
        app.cameras
            .statuses
            .write()
            .expect("verrou caméras")
            .insert(cam.id, status.clone());
        if changed {
            app.hub.publish(
                "camera_status",
                &serde_json::json!({ "camera_id": cam.id, "status": app.cameras.status(cam.id) }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(url: &str) -> CameraInput {
        CameraInput {
            name: "Entrée".into(),
            location: Some("Porte d'entrée".into()),
            room_id: None,
            stream_url: url.into(),
            substream_url: None,
            enabled: true,
            protocol: "auto".into(),
            transcode: "none".into(),
            always_on: false,
            sort_order: None,
            username: None,
            password: None,
            clear_credentials: false,
            onvif_enabled: false,
            onvif_port: 80,
            motion_detection: false,
            motion_sensitivity: 50,
        }
    }

    fn lan() -> NetworkPolicy {
        NetworkPolicy::new(vec!["192.168.1.0/24".parse().unwrap()])
    }

    fn codecs(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn auto_transcode_leaves_browser_codecs_alone() {
        for probed in [
            codecs(&["H264", "G711"]),
            codecs(&["VP8"]),
            codecs(&["VP9", "Opus"]),
            codecs(&["AV1"]),
            codecs(&["H264", "VND.ONVIF.METADATA"]),
            Vec::new(),
        ] {
            assert_eq!(auto_transcode_for(&probed), Transcode::None, "codecs : {probed:?}");
        }
    }

    #[test]
    fn auto_transcode_converts_sound_the_webrtc_drops() {
        // Caméra du babyphone (Shelly) : H.264 + AAC, lecteur WebRTC muet sans conversion.
        for probed in [
            codecs(&["H264", "MPEG4Audio"]),
            codecs(&["VP9", "MPA"]),
            codecs(&["MPEG4Audio"]),
        ] {
            assert_eq!(auto_transcode_for(&probed), Transcode::Audio, "codecs : {probed:?}");
        }
        // Avec un codec vidéo à convertir, le transcodage H.264 convertit aussi le son.
        assert_eq!(
            auto_transcode_for(&codecs(&["H265", "MPEG4Audio"])),
            Transcode::H264p1080
        );
        // Sonde réelle : `MPEG4-GENERIC` ramené à `MPEG4Audio`.
        let probed: Vec<String> = ["H264", "MPEG4-GENERIC"].iter().map(|c| normalize_codec(c)).collect();
        assert_eq!(auto_transcode_for(&probed), Transcode::Audio);
    }

    #[test]
    fn auto_transcode_converts_undecodable_video_codecs() {
        for probed in [
            codecs(&["H265", "MPEG4Audio"]),
            codecs(&["h265"]),
            codecs(&["MJPEG"]),
            codecs(&["MPEG4VIDEO"]),
        ] {
            assert_eq!(auto_transcode_for(&probed), Transcode::H264p1080, "codecs : {probed:?}");
        }
    }

    #[tokio::test]
    async fn credentials_are_extracted_from_url() {
        let v = validate_input(input("rtsp://admin:secret@192.168.1.196:554/stream1"), &lan())
            .await
            .unwrap();
        assert_eq!(v.stream_url, "rtsp://192.168.1.196:554/stream1");
        assert_eq!(v.credentials, Some(("admin".into(), Some("secret".into()))));
    }

    #[tokio::test]
    async fn http_mjpeg_streams_are_accepted() {
        let v = validate_input(input("http://192.168.1.196:81/stream?t=1"), &lan())
            .await
            .unwrap();
        assert_eq!(v.stream_url, "http://192.168.1.196:81/stream?t=1");
        assert!(v.credentials.is_none());
    }

    #[tokio::test]
    async fn explicit_credentials_take_precedence() {
        let mut i = input("rtsp://a:b@192.168.1.196/stream1");
        i.username = Some("other".into());
        i.password = Some("pwd".into());
        let v = validate_input(i, &lan()).await.unwrap();
        assert_eq!(v.credentials, Some(("other".into(), Some("pwd".into()))));
    }

    #[tokio::test]
    async fn ssrf_targets_are_rejected() {
        for url in [
            "rtsp://127.0.0.1/x",
            "rtsp://169.254.169.254/latest",
            "rtsp://10.0.0.5/x",
            "http://169.254.169.254/latest/meta-data",
            "http://10.0.0.5:81/stream",
            "ftp://192.168.1.10/x",
        ] {
            let err = validate_input(input(url), &lan()).await;
            assert!(
                matches!(err, Err(AppError::Validation(_))),
                "{url} aurait dû être refusée"
            );
        }
    }

    #[tokio::test]
    async fn invalid_options_are_reported_per_field() {
        let mut i = input("rtsp://192.168.1.196/stream1");
        i.protocol = "flash".into();
        i.transcode = "mpeg2".into();
        i.name = "  ".into();
        i.motion_sensitivity = 0;
        match validate_input(i, &lan()).await {
            Err(AppError::Validation(fields)) => {
                let names: Vec<&str> = fields.iter().map(|f| f.field.as_str()).collect();
                assert!(names.contains(&"protocol") && names.contains(&"transcode") && names.contains(&"name"));
                assert!(names.contains(&"motion_sensitivity"));
            }
            other => panic!("validation attendue, obtenu {other:?}", other = other.is_ok()),
        }
    }

    #[tokio::test]
    async fn motion_analysis_and_onvif_are_exclusive() {
        let mut i = input("rtsp://192.168.1.196/stream1");
        i.motion_detection = true;
        assert!(validate_input(i.clone(), &lan()).await.is_ok());
        i.onvif_enabled = true;
        match validate_input(i, &lan()).await {
            Err(AppError::Validation(fields)) => assert_eq!(fields[0].field, "motion_detection"),
            other => panic!("validation attendue, obtenu {other:?}", other = other.is_ok()),
        }
    }

    #[test]
    fn sdp_codecs_are_normalized() {
        assert_eq!(normalize_codec("H265"), "H265");
        assert_eq!(normalize_codec("PCMU"), "G711");
        assert_eq!(normalize_codec("opus"), "Opus");
    }

    #[test]
    fn path_names_are_stable_and_short() {
        let id = Uuid::parse_str("0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        assert_eq!(path_name_for(id), "cam-0f8fad5bd9cb");
    }
}
