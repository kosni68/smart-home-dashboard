//! Client de l'API de contrôle MediaMTX (v3) et construction des chemins.
//!
//! Chaque caméra correspond à un chemin `cam-xxxxxxxxxxxx` (flux principal)
//! et éventuellement `cam-xxxxxxxxxxxx-sub` (flux secondaire pour la grille).
//! En mode transcodage, la source est publiée sur `…-src` et FFmpeg (à la
//! demande uniquement) republie un flux H.264 sur le chemin consulté. Un son
//! que le WebRTC ne transporte pas (AAC) est converti en Opus de la même
//! façon, l'image étant alors copiée sans réencodage.
//!
//! Enregistrement sur événement : le chemin `…-rec` lit le flux principal via
//! le serveur RTSP interne et l'enregistre. Il reste en veille (« à la
//! demande », sans lecteur) et n'est activé que pendant un événement : la
//! caméra n'est donc sollicitée que pendant l'enregistrement, et les lecteurs
//! du flux en direct ne sont pas perturbés.
//!
//! Avec pré-enregistrement, le chemin `…-pre` lit le flux principal en
//! permanence et l'enregistre par morceaux de quelques secondes, effacés par
//! MediaMTX au bout de 10 minutes (place bornée même si le backend s'arrête).
//! À la fin de chaque morceau, MediaMTX attend la durée du pré-enregistrement,
//! demande au backend si le morceau recouvre un événement
//! (`/api/internal/recording-segments`) et, si oui, le relie (lien physique,
//! sans copie) dans le dossier du chemin `…-rec`, qui ne fait plus que
//! conserver et servir les vidéos.

use std::{path::Path, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::config::{MediaMtxConfig, Secret};

/// Port du serveur RTSP interne de MediaMTX (`rtspAddress` de mediamtx.yml).
pub const INTERNAL_RTSP_PORT: u16 = 8554;
/// Dossier des enregistrements dans le conteneur MediaMTX (volume dédié).
pub const RECORD_DIR: &str = "/recordings";
pub const RECORD_PATH: &str = "/recordings/%path/%Y-%m-%d_%H-%M-%S-%f";
/// Durée d'un morceau du tampon de pré-enregistrement (coupé sur image clé).
pub const PRE_SEGMENT_SECONDS: u32 = 4;
/// Conservation du tampon de pré-enregistrement par MediaMTX, au format
/// qu'il renvoie (« 10m » est relu « 10m0s » : comparaison stable).
const PRE_BUFFER_RETENTION: &str = "10m0s";
/// Marge ajoutée à l'attente du crochet avant de consulter le backend.
pub const PRE_HOOK_MARGIN_SECONDS: u32 = 10;
/// Route du backend consultée par le crochet de fin de morceau.
pub const SEGMENT_HOOK_ROUTE: &str = "/api/internal/recording-segments";

#[derive(Clone)]
pub struct MediaMtxClient {
    http: reqwest::Client,
    base: String,
    playback_base: String,
    rtsp_base: String,
    user: Option<String>,
    password: Option<Secret>,
}

/// Plage enregistrée renvoyée par le serveur de relecture (morceaux
/// contigus réunis) ou morceau renvoyé par l'API de contrôle.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct RecordedSpan {
    pub start: DateTime<Utc>,
    pub duration: f64,
}

impl RecordedSpan {
    pub fn end(&self) -> DateTime<Utc> {
        self.start + chrono::Duration::milliseconds((self.duration * 1000.0).round() as i64)
    }

    /// La plage recouvre-t-elle la période `[from, to)` ?
    pub fn overlaps(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> bool {
        self.end() > from && self.start < to
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PathState {
    pub name: String,
    pub ready: bool,
    pub tracks: Vec<String>,
    pub readers: usize,
    pub source_type: Option<String>,
    pub bytes_received: u64,
}

impl MediaMtxClient {
    pub fn new(cfg: &MediaMtxConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .connect_timeout(Duration::from_secs(3))
            .build()
            .expect("client HTTP");
        Self {
            http,
            base: cfg.api_url.trim_end_matches('/').to_string(),
            playback_base: cfg.playback_url.trim_end_matches('/').to_string(),
            rtsp_base: cfg.rtsp_url.trim_end_matches('/').to_string(),
            user: cfg.api_user.clone(),
            password: cfg.api_password.clone(),
        }
    }

    /// Plages enregistrées d'un chemin sur une période (serveur de relecture).
    pub async fn recorded_spans(
        &self,
        path: &str,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<RecordedSpan>, String> {
        let req = self.http.get(format!("{}/list", self.playback_base)).query(&[
            ("path", path.to_string()),
            ("start", from.to_rfc3339()),
            ("end", to.to_rfc3339()),
        ]);
        let resp = self.send(req).await?;
        // 404 : aucun enregistrement sur la période.
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        Self::check(resp).await?.json().await.map_err(|e| e.to_string())
    }

    /// Télécharge dans `dest` la vidéo MP4 d'une période (serveur de
    /// relecture) ; échoue au-delà de `max_bytes`. Renvoie la taille écrite.
    pub async fn download_mp4(
        &self,
        path: &str,
        start: DateTime<Utc>,
        duration_seconds: f64,
        dest: &Path,
        max_bytes: u64,
    ) -> Result<u64, String> {
        let req = self
            .http
            .get(format!("{}/get", self.playback_base))
            .query(&[
                ("path", path.to_string()),
                ("start", start.to_rfc3339_opts(SecondsFormat::Micros, true)),
                ("duration", format!("{duration_seconds:.3}")),
                ("format", "mp4".to_string()),
            ])
            // Génération et transfert d'une vidéo de plusieurs centaines de Mo.
            .timeout(Duration::from_secs(300));
        let mut resp = Self::check(self.send(req).await?).await?;
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| format!("cache vidéo : {e}"))?;
        let mut written = 0u64;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("passerelle vidéo : {}", e.without_url()))?
        {
            written += chunk.len() as u64;
            if written > max_bytes {
                return Err("vidéo trop volumineuse pour le cache de relecture".into());
            }
            file.write_all(&chunk).await.map_err(|e| format!("cache vidéo : {e}"))?;
        }
        file.flush().await.map_err(|e| format!("cache vidéo : {e}"))?;
        Ok(written)
    }

    /// Morceaux enregistrés d'un chemin (API de contrôle).
    pub async fn recording_segments(&self, path: &str) -> Result<Vec<RecordedSpan>, String> {
        let resp = self
            .send(self.request(reqwest::Method::GET, &format!("/v3/recordings/get/{path}")))
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let body: Value = match Self::check(resp).await {
            Ok(resp) => resp.json().await.map_err(|e| e.to_string())?,
            // Enregistrement désactivé depuis : le chemin n'existe plus.
            Err(e) if e.contains("is not configured") => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        serde_json::from_value(body.get("segments").cloned().unwrap_or_else(|| json!([]))).map_err(|e| e.to_string())
    }

    /// Supprime un morceau enregistré, désigné par son début exact.
    pub async fn delete_segment(&self, path: &str, start: DateTime<Utc>) -> Result<(), String> {
        let req = self
            .request(reqwest::Method::DELETE, "/v3/recordings/deletesegment")
            .query(&[
                ("path", path.to_string()),
                ("start", start.to_rfc3339_opts(SecondsFormat::Micros, true)),
            ]);
        match Self::check(self.send(req).await?).await {
            Ok(_) => Ok(()),
            // Déjà effacé (rétention de la passerelle).
            Err(e) if e.contains("no such file") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// URL de lecture d'un chemin par le serveur RTSP interne.
    pub fn rtsp_url(&self, path: &str) -> String {
        format!("{}/{path}", self.rtsp_base)
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let req = self.http.request(method, format!("{}{}", self.base, path));
        match &self.user {
            Some(user) => req.basic_auth(user, self.password.as_ref().map(|p| p.expose().to_string())),
            None => req,
        }
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
        req.send().await.map_err(|e| {
            if e.is_timeout() {
                "passerelle vidéo : délai de réponse dépassé".to_string()
            } else if e.is_connect() {
                "passerelle vidéo injoignable".to_string()
            } else {
                format!("passerelle vidéo : {}", e.without_url())
            }
        })
    }

    async fn check(resp: reqwest::Response) -> Result<reqwest::Response, String> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let body = resp.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| body.chars().take(200).collect());
        Err(match status.as_u16() {
            401 | 403 => {
                "passerelle vidéo : authentification API refusée (MEDIAMTX_API_USER / MEDIAMTX_API_PASSWORD)".into()
            }
            code => format!("passerelle vidéo : erreur {code} {detail}"),
        })
    }

    pub async fn info(&self) -> Result<Value, String> {
        let resp = self.send(self.request(reqwest::Method::GET, "/v3/info")).await?;
        Self::check(resp).await?.json().await.map_err(|e| e.to_string())
    }

    /// Configuration des chemins gérés dynamiquement.
    pub async fn list_config_paths(&self) -> Result<Vec<Value>, String> {
        let resp = self
            .send(self.request(reqwest::Method::GET, "/v3/config/paths/list?itemsPerPage=1000"))
            .await?;
        let body: Value = Self::check(resp).await?.json().await.map_err(|e| e.to_string())?;
        Ok(body.get("items").and_then(Value::as_array).cloned().unwrap_or_default())
    }

    pub async fn replace_path(&self, name: &str, conf: &Value) -> Result<(), String> {
        let resp = self
            .send(
                self.request(reqwest::Method::POST, &format!("/v3/config/paths/replace/{name}"))
                    .json(conf),
            )
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            let resp = self
                .send(
                    self.request(reqwest::Method::POST, &format!("/v3/config/paths/add/{name}"))
                        .json(conf),
                )
                .await?;
            Self::check(resp).await?;
            return Ok(());
        }
        Self::check(resp).await?;
        Ok(())
    }

    pub async fn delete_path(&self, name: &str) -> Result<(), String> {
        let resp = self
            .send(self.request(reqwest::Method::DELETE, &format!("/v3/config/paths/delete/{name}")))
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::check(resp).await?;
        Ok(())
    }

    /// État d'exécution des chemins (source prête, pistes, lecteurs).
    pub async fn list_paths(&self) -> Result<Vec<PathState>, String> {
        let resp = self
            .send(self.request(reqwest::Method::GET, "/v3/paths/list?itemsPerPage=1000"))
            .await?;
        let body: Value = Self::check(resp).await?.json().await.map_err(|e| e.to_string())?;
        Ok(body
            .get("items")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(parse_path_state).collect())
            .unwrap_or_default())
    }
}

pub fn parse_path_state(v: &Value) -> PathState {
    let tracks = v
        .get("tracks")
        .and_then(Value::as_array)
        .map(|t| {
            t.iter()
                .filter_map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .or_else(|| x.get("codec").and_then(Value::as_str).map(str::to_string))
                })
                .collect()
        })
        .unwrap_or_default();
    PathState {
        name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        ready: v
            .get("ready")
            .and_then(Value::as_bool)
            .or_else(|| v.get("online").and_then(Value::as_bool))
            .unwrap_or(false),
        tracks,
        readers: v.get("readers").and_then(Value::as_array).map(Vec::len).unwrap_or(0),
        source_type: v
            .get("source")
            .and_then(|s| s.get("type"))
            .and_then(Value::as_str)
            .map(str::to_string),
        bytes_received: v.get("bytesReceived").and_then(Value::as_u64).unwrap_or(0),
    }
}

pub fn is_video_codec(codec: &str) -> bool {
    matches!(
        codec.to_ascii_uppercase().as_str(),
        "H264" | "H265" | "VP8" | "VP9" | "AV1" | "MJPEG" | "MPEG4VIDEO" | "MPEG1VIDEO"
    )
}

/// Son que MediaMTX ne sait pas transmettre en WebRTC (AAC, MPEG-1/2, AC-3) :
/// la piste serait écartée et le lecteur resterait muet. Noms SDP ramenés par
/// `normalize_codec`, ou noms de l'API MediaMTX.
pub fn is_webrtc_incompatible_audio(codec: &str) -> bool {
    matches!(
        codec.to_ascii_uppercase().as_str(),
        "MPEG4AUDIO" | "MPEG-4 AUDIO" | "MPA" | "MPEG-1/2 AUDIO" | "AC3" | "AC-3"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transcode {
    None,
    H264p720,
    H264p1080,
    /// Son converti en Opus, image copiée telle quelle. Appliqué d'office,
    /// jamais choisi dans la configuration de la caméra.
    Audio,
}

impl Transcode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "h264_720p" => Some(Self::H264p720),
            "h264_1080p" => Some(Self::H264p1080),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PathSpec {
    pub name: String,
    pub conf: Value,
}

fn source_conf(url: &str, on_demand: bool) -> Value {
    json!({
        "source": url,
        "rtspTransport": "tcp",
        "sourceOnDemand": on_demand,
        "sourceOnDemandStartTimeout": "15s",
        "sourceOnDemandCloseAfter": "20s",
    })
}

/// Commande FFmpeg de transcodage H.264 (exécutée par MediaMTX à la demande).
fn ffmpeg_command(source_path: &str, height: Option<u32>, bitrate_k: u32) -> String {
    let scale = height.map(|h| format!(" -vf scale=-2:{h}")).unwrap_or_default();
    format!(
        "ffmpeg -hide_banner -loglevel error -rtsp_transport tcp -i rtsp://127.0.0.1:$RTSP_PORT/{source_path} \
         -map 0:v:0 -map 0:a:0? -c:v libx264 -preset veryfast -tune zerolatency -profile:v main -pix_fmt yuv420p{scale} \
         -force_key_frames expr:gte(t,n_forced*2) -b:v {bitrate_k}k -maxrate {bitrate_k}k -bufsize {buf}k \
         -c:a libopus -b:a 32k -ar 48000 -ac 1 -f rtsp -rtsp_transport tcp rtsp://127.0.0.1:$RTSP_PORT/$MTX_PATH",
        buf = bitrate_k * 2
    )
}

/// Commande FFmpeg convertissant le seul son en Opus, l'image étant copiée
/// sans réencodage (coût négligeable).
fn ffmpeg_audio_command(source_path: &str) -> String {
    format!(
        "ffmpeg -hide_banner -loglevel error -rtsp_transport tcp -i rtsp://127.0.0.1:$RTSP_PORT/{source_path} \
         -map 0:v:0? -map 0:a:0? -c:v copy \
         -c:a libopus -b:a 32k -ar 48000 -ac 1 -f rtsp -rtsp_transport tcp rtsp://127.0.0.1:$RTSP_PORT/$MTX_PATH"
    )
}

/// Flux HTTP(S) (MJPEG d'ESP32-CAM, etc.) : MediaMTX ne sait pas l'ingérer,
/// FFmpeg le lit et le publie en H.264.
pub fn is_http_source(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Argument entre apostrophes pour le découpage façon shell de MediaMTX ;
/// `$` est encodé pour échapper à la substitution de variables.
fn quote_arg(arg: &str) -> String {
    format!("'{}'", arg.replace('$', "%24").replace('\'', r"'\''"))
}

/// Commande FFmpeg lisant un flux HTTP (MJPEG…) et le publiant en H.264.
fn ffmpeg_http_command(url: &str, height: Option<u32>, bitrate_k: u32) -> String {
    let scale = match height {
        Some(h) => format!("scale=-2:{h}"),
        // Dimensions paires exigées par libx264 en yuv420p.
        None => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    };
    format!(
        "ffmpeg -hide_banner -loglevel error -use_wallclock_as_timestamps 1 -i {input} \
         -map 0:v:0 -map 0:a:0? -c:v libx264 -preset veryfast -tune zerolatency -profile:v main -pix_fmt yuv420p -vf {scale} \
         -force_key_frames expr:gte(t,n_forced*2) -b:v {bitrate_k}k -maxrate {bitrate_k}k -bufsize {buf}k \
         -c:a libopus -b:a 32k -ar 48000 -ac 1 -f rtsp -rtsp_transport tcp rtsp://127.0.0.1:$RTSP_PORT/$MTX_PATH",
        input = quote_arg(url),
        buf = bitrate_k * 2
    )
}

fn http_stream_spec(path: &str, url: &str, transcode: Transcode, always_on: bool, is_sub: bool) -> PathSpec {
    let (height, bitrate) = match (transcode, is_sub) {
        (_, true) => (None, 800),
        (Transcode::H264p1080, false) => (Some(1080), 4500),
        (Transcode::H264p720, false) => (Some(720), 2500),
        (Transcode::None | Transcode::Audio, false) => (None, 2500),
    };
    let command = ffmpeg_http_command(url, height, bitrate);
    let conf = if always_on {
        json!({
            "source": "publisher",
            "runOnInit": command,
            "runOnInitRestart": true,
        })
    } else {
        json!({
            "source": "publisher",
            "runOnDemand": command,
            "runOnDemandRestart": true,
            "runOnDemandStartTimeout": "20s",
            "runOnDemandCloseAfter": "20s",
        })
    };
    PathSpec {
        name: path.to_string(),
        conf,
    }
}

fn stream_specs(path: &str, url: &str, transcode: Transcode, always_on: bool, is_sub: bool) -> Vec<PathSpec> {
    if is_http_source(url) {
        return vec![http_stream_spec(path, url, transcode, always_on, is_sub)];
    }
    match transcode {
        Transcode::None => vec![PathSpec {
            name: path.to_string(),
            conf: source_conf(url, !always_on),
        }],
        t => {
            let src = format!("{path}-src");
            let command = match (t, is_sub) {
                (Transcode::Audio, _) => ffmpeg_audio_command(&src),
                (_, true) => ffmpeg_command(&src, None, 800),
                (Transcode::H264p1080, false) => ffmpeg_command(&src, Some(1080), 4500),
                _ => ffmpeg_command(&src, Some(720), 2500),
            };
            vec![
                PathSpec {
                    name: src.clone(),
                    conf: source_conf(url, true),
                },
                PathSpec {
                    name: path.to_string(),
                    conf: json!({
                        "source": "publisher",
                        "runOnDemand": command,
                        "runOnDemandRestart": true,
                        "runOnDemandStartTimeout": "20s",
                        "runOnDemandCloseAfter": "20s",
                    }),
                },
            ]
        }
    }
}

/// Enregistrement sur événement d'une caméra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingSpec<'a> {
    /// Enregistrement en cours : la source du chemin `…-rec` est démarrée.
    pub active: bool,
    pub retention_days: u32,
    /// Secondes conservées avant chaque événement (0 : pas de pré-enregistrement).
    pub pre_record_seconds: u32,
    /// Adresse du backend vue depuis MediaMTX (crochet de fin de morceau).
    pub callback_url: &'a str,
    /// Jeton du crochet ([`hook_token`]).
    pub hook_token: &'a str,
}

pub fn recording_path(path_name: &str) -> String {
    format!("{path_name}-rec")
}

pub fn pre_record_path(path_name: &str) -> String {
    format!("{path_name}-pre")
}

/// Jeton présenté par le crochet de fin de morceau, dérivé de la clé de
/// l'application. MediaMTX ne transmet pas ses variables `MTX_*` (ni donc les
/// identifiants de son API) aux commandes qu'il lance : le jeton figure dans
/// la commande. Il ne permet que de demander si un morceau est à conserver.
pub fn hook_token(secret_key: &str) -> String {
    crate::crypto::sha256_hex(&format!("mediamtx-segment-hook:{secret_key}"))
}

/// Crochet de fin de morceau du tampon : après `delay` secondes, le backend
/// indique si le morceau recouvre un événement ; si oui, il est relié dans le
/// dossier du chemin d'enregistrement. Fin du morceau d'après sa date de
/// modification, indépendante du fuseau horaire des noms de fichier.
fn segment_hook(rec_path: &str, delay: u32, callback_url: &str, token: &str) -> String {
    format!(
        "sh -c 'sleep {delay}; \
         wget -q -O /dev/null --header \"Authorization: Bearer {token}\" \
         \"{callback_url}{SEGMENT_HOOK_ROUTE}?path=$MTX_PATH&end=$(stat -c %Y \"$MTX_SEGMENT_PATH\")&duration=$MTX_SEGMENT_DURATION\" \
         && mkdir -p {RECORD_DIR}/{rec_path} && ln -f \"$MTX_SEGMENT_PATH\" {RECORD_DIR}/{rec_path}/'"
    )
}

/// Chemins MediaMTX d'une caméra (URL contenant les identifiants éventuels).
pub fn build_path_specs(
    path_name: &str,
    main_url: &str,
    sub_url: Option<&str>,
    transcode: Transcode,
    always_on: bool,
    recording: Option<RecordingSpec<'_>>,
) -> Vec<PathSpec> {
    let mut specs = stream_specs(path_name, main_url, transcode, always_on, false);
    if let Some(sub) = sub_url {
        specs.extend(stream_specs(&format!("{path_name}-sub"), sub, transcode, false, true));
    }
    match recording {
        Some(rec) if rec.pre_record_seconds > 0 => {
            let rec_path = recording_path(path_name);
            // Tampon permanent, même flux que le direct (H.264 si transcodé).
            specs.push(PathSpec {
                name: pre_record_path(path_name),
                conf: json!({
                    "source": format!("rtsp://127.0.0.1:{INTERNAL_RTSP_PORT}/{path_name}"),
                    "rtspTransport": "tcp",
                    "sourceOnDemand": false,
                    "record": true,
                    "recordPath": RECORD_PATH,
                    "recordFormat": "fmp4",
                    "recordSegmentDuration": format!("{PRE_SEGMENT_SECONDS}s"),
                    "recordDeleteAfter": PRE_BUFFER_RETENTION,
                    "runOnRecordSegmentComplete": segment_hook(
                        &rec_path,
                        rec.pre_record_seconds + PRE_HOOK_MARGIN_SECONDS,
                        rec.callback_url,
                        rec.hook_token,
                    ),
                }),
            });
            // Conservation et relecture seulement : aucune source, les
            // morceaux y sont reliés par le crochet.
            specs.push(PathSpec {
                name: rec_path,
                conf: json!({
                    "source": "publisher",
                    "record": true,
                    "recordPath": RECORD_PATH,
                    "recordFormat": "fmp4",
                    "recordDeleteAfter": format!("{}d", rec.retention_days),
                }),
            });
        }
        // Même flux que le direct (H.264 si transcodé) : relecture dans le navigateur.
        Some(rec) => specs.push(PathSpec {
            name: recording_path(path_name),
            conf: json!({
                "source": format!("rtsp://127.0.0.1:{INTERNAL_RTSP_PORT}/{path_name}"),
                "rtspTransport": "tcp",
                "sourceOnDemand": !rec.active,
                "sourceOnDemandStartTimeout": "20s",
                "sourceOnDemandCloseAfter": "5s",
                "record": true,
                "recordPath": RECORD_PATH,
                "recordFormat": "fmp4",
                // Format renvoyé tel quel par MediaMTX (comparaison stable).
                "recordDeleteAfter": format!("{}d", rec.retention_days),
            }),
        }),
        None => {}
    }
    specs
}

/// Compare les clés gérées par le backend avec la configuration existante.
pub fn conf_matches(existing: &Value, desired: &Value) -> bool {
    desired
        .as_object()
        .is_some_and(|d| d.iter().all(|(k, v)| existing.get(k).is_some_and(|e| e == v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_sources_are_published_by_ffmpeg_in_h264() {
        let specs = build_path_specs(
            "cam-abc",
            "http://192.168.1.84:81/stream?t=1",
            None,
            Transcode::None,
            false,
            None,
        );
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "cam-abc");
        assert_eq!(specs[0].conf["source"], "publisher");
        let cmd = specs[0].conf["runOnDemand"].as_str().unwrap();
        assert!(cmd.contains("-i 'http://192.168.1.84:81/stream?t=1'"));
        assert!(cmd.contains("-c:v libx264"));
        assert!(cmd.contains("scale=trunc(iw/2)*2:trunc(ih/2)*2"));
        assert!(cmd.ends_with("rtsp://127.0.0.1:$RTSP_PORT/$MTX_PATH"));
    }

    #[test]
    fn always_on_http_sources_start_at_init() {
        let specs = build_path_specs("cam-abc", "https://h/mjpg", None, Transcode::H264p720, true, None);
        let cmd = specs[0].conf["runOnInit"].as_str().unwrap();
        assert!(cmd.contains("scale=-2:720"));
        assert!(specs[0].conf.get("runOnDemand").is_none());
    }

    #[test]
    fn http_urls_are_quoted_for_mediamtx() {
        assert_eq!(quote_arg("http://h/a'b$c"), r"'http://h/a'\''b%24c'");
        assert!(is_http_source("HTTP://h/x"));
        assert!(!is_http_source("rtsp://h/x"));
    }

    #[test]
    fn passthrough_camera_uses_on_demand_source() {
        let specs = build_path_specs(
            "cam-abc",
            "rtsp://192.168.1.196:554/stream1",
            None,
            Transcode::None,
            false,
            None,
        );
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].conf["source"], "rtsp://192.168.1.196:554/stream1");
        assert_eq!(specs[0].conf["sourceOnDemand"], true);
        assert_eq!(specs[0].conf["rtspTransport"], "tcp");
    }

    #[test]
    fn substream_gets_its_own_path() {
        let specs = build_path_specs(
            "cam-abc",
            "rtsp://h/stream1",
            Some("rtsp://h/stream2"),
            Transcode::None,
            true,
            None,
        );
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].conf["sourceOnDemand"], false);
        assert_eq!(specs[1].name, "cam-abc-sub");
        assert_eq!(specs[1].conf["sourceOnDemand"], true);
    }

    #[test]
    fn transcoding_publishes_h264_on_view_path() {
        let specs = build_path_specs("cam-abc", "rtsp://h/stream1", None, Transcode::H264p720, false, None);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].name, "cam-abc-src");
        let cmd = specs[1].conf["runOnDemand"].as_str().unwrap();
        assert!(cmd.contains("rtsp://127.0.0.1:$RTSP_PORT/cam-abc-src"));
        assert!(cmd.contains("libx264"));
        assert!(cmd.contains("scale=-2:720"));
        assert!(cmd.ends_with("$MTX_PATH"));
    }

    #[test]
    fn audio_transcoding_copies_the_image_and_converts_the_sound_to_opus() {
        let specs = build_path_specs(
            "cam-abc",
            "rtsp://h/stream1",
            Some("rtsp://h/stream2"),
            Transcode::Audio,
            false,
            None,
        );
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["cam-abc-src", "cam-abc", "cam-abc-sub-src", "cam-abc-sub"]);
        assert_eq!(specs[0].conf["source"], "rtsp://h/stream1");
        for (view, src) in [(&specs[1], "cam-abc-src"), (&specs[3], "cam-abc-sub-src")] {
            assert_eq!(view.conf["source"], "publisher");
            let cmd = view.conf["runOnDemand"].as_str().unwrap();
            assert!(cmd.contains(&format!("-i rtsp://127.0.0.1:$RTSP_PORT/{src} ")));
            assert!(cmd.contains("-c:v copy"), "image non réencodée : {cmd}");
            assert!(!cmd.contains("libx264") && !cmd.contains("scale"));
            assert!(cmd.contains("-c:a libopus"));
            assert!(cmd.ends_with("rtsp://127.0.0.1:$RTSP_PORT/$MTX_PATH"));
        }
    }

    #[test]
    fn aac_and_other_non_webrtc_sounds_are_detected() {
        for codec in ["MPEG4Audio", "MPEG-4 Audio", "MPA", "AC3"] {
            assert!(is_webrtc_incompatible_audio(codec), "{codec}");
        }
        for codec in ["Opus", "G711", "G722", "LPCM", "H264", "VND.ONVIF.METADATA"] {
            assert!(!is_webrtc_incompatible_audio(codec), "{codec}");
        }
    }

    #[test]
    fn recording_path_reads_the_live_view_only_during_events() {
        let idle = RecordingSpec {
            active: false,
            retention_days: 7,
            pre_record_seconds: 0,
            callback_url: "http://backend:8080",
            hook_token: "jeton",
        };
        let specs = build_path_specs("cam-abc", "rtsp://h/s", None, Transcode::H264p720, false, Some(idle));
        let rec = specs.iter().find(|s| s.name == "cam-abc-rec").unwrap();
        assert_eq!(
            rec.conf["source"], "rtsp://127.0.0.1:8554/cam-abc",
            "flux H.264 transcodé"
        );
        assert_eq!(rec.conf["sourceOnDemand"], true, "en veille hors événement");
        assert_eq!(rec.conf["record"], true);
        assert_eq!(rec.conf["recordDeleteAfter"], "7d");
        let active = build_path_specs(
            "cam-abc",
            "rtsp://h/s",
            None,
            Transcode::None,
            false,
            Some(RecordingSpec { active: true, ..idle }),
        );
        assert_eq!(active.last().unwrap().conf["sourceOnDemand"], false);
        assert!(!active.iter().any(|s| s.name.ends_with("-pre")), "pas de tampon");
    }

    #[test]
    fn pre_recording_keeps_a_rolling_buffer_and_a_passive_recording_path() {
        let spec = RecordingSpec {
            active: false,
            retention_days: 7,
            pre_record_seconds: 10,
            callback_url: "http://backend:8080",
            hook_token: "jeton",
        };
        let specs = build_path_specs("cam-abc", "rtsp://h/s", None, Transcode::None, false, Some(spec));
        let pre = specs.iter().find(|s| s.name == "cam-abc-pre").expect("tampon");
        assert_eq!(pre.conf["source"], "rtsp://127.0.0.1:8554/cam-abc");
        assert_eq!(pre.conf["sourceOnDemand"], false, "lecture permanente");
        assert_eq!(pre.conf["record"], true);
        assert_eq!(pre.conf["recordSegmentDuration"], "4s");
        assert_eq!(pre.conf["recordDeleteAfter"], "10m0s");
        // Commande exacte, vérifiée dans le conteneur MediaMTX (busybox).
        assert_eq!(
            pre.conf["runOnRecordSegmentComplete"],
            "sh -c 'sleep 20; \
             wget -q -O /dev/null --header \"Authorization: Bearer jeton\" \
             \"http://backend:8080/api/internal/recording-segments?path=$MTX_PATH&end=$(stat -c %Y \"$MTX_SEGMENT_PATH\")&duration=$MTX_SEGMENT_DURATION\" \
             && mkdir -p /recordings/cam-abc-rec && ln -f \"$MTX_SEGMENT_PATH\" /recordings/cam-abc-rec/'"
        );
        let token = hook_token("0123456789abcdef0123456789abcdef");
        assert!(
            token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()),
            "sûr dans la commande"
        );
        assert_ne!(token, hook_token("une-autre-cle-0123456789abcdefghij"));

        let rec = specs.iter().find(|s| s.name == "cam-abc-rec").unwrap();
        assert_eq!(rec.conf["source"], "publisher", "aucune lecture de la caméra");
        assert_eq!(rec.conf["record"], true);
        assert_eq!(rec.conf["recordDeleteAfter"], "7d");
        assert!(RECORD_PATH.starts_with(RECORD_DIR));
    }

    #[test]
    fn recorded_spans_are_parsed() {
        let spans: Vec<RecordedSpan> = serde_json::from_str(
            r#"[{"start":"2026-10-27T13:56:21.372461Z","duration":12.199,"url":"http://x/get?path=a"}]"#,
        )
        .unwrap();
        assert_eq!(spans[0].duration, 12.199);
        assert!(spans[0].start.to_rfc3339().starts_with("2026-10-27T13:56:21.372461"));
    }

    #[test]
    fn recorded_segments_know_their_end_and_overlaps() {
        // Réponse de /v3/recordings/get/{chemin} (MediaMTX 1.21).
        let body = json!({"name": "cam-a-rec", "segments": [
            {"start": "2026-10-31T07:52:02.313032Z", "duration": 4.052},
            {"start": "2026-10-31T07:52:06.313032Z", "duration": 4.052}
        ]});
        let segments: Vec<RecordedSpan> = serde_json::from_value(body["segments"].clone()).unwrap();
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        assert_eq!(segments[0].end(), at("2026-10-31T07:52:06.365032Z"));
        assert!(segments[0].overlaps(at("2026-10-31T07:52:06Z"), at("2026-10-31T07:53:00Z")));
        assert!(!segments[0].overlaps(at("2026-10-31T07:52:06.4Z"), at("2026-10-31T07:53:00Z")));
        assert!(!segments[1].overlaps(at("2026-10-31T07:51:00Z"), at("2026-10-31T07:52:06.313032Z")));
        assert_eq!(
            segments[1].start.to_rfc3339_opts(SecondsFormat::Micros, true),
            "2026-10-31T07:52:06.313032Z",
            "début exact attendu par deletesegment"
        );
    }

    #[test]
    fn conf_comparison_only_checks_managed_keys() {
        let desired = json!({"source": "rtsp://a", "sourceOnDemand": true});
        let existing = json!({"name": "cam", "source": "rtsp://a", "sourceOnDemand": true, "record": false});
        assert!(conf_matches(&existing, &desired));
        let changed = json!({"source": "rtsp://b", "sourceOnDemand": true});
        assert!(!conf_matches(&changed, &desired));
    }

    #[test]
    fn path_state_parsing_is_tolerant() {
        let v = json!({"name": "cam-a", "ready": true, "tracks": ["H265", "G711"], "readers": [{"type": "webRTCSession"}], "source": {"type": "rtspSource"}, "bytesReceived": 1234});
        let s = parse_path_state(&v);
        assert!(s.ready);
        assert_eq!(s.tracks, vec!["H265", "G711"]);
        assert_eq!(s.readers, 1);
        assert_eq!(s.source_type.as_deref(), Some("rtspSource"));
        let empty = parse_path_state(&json!({"name": "x"}));
        assert!(!empty.ready);
    }
}
