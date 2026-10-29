//! Client de l'API de contrôle MediaMTX (v3) et construction des chemins.
//!
//! Chaque caméra correspond à un chemin `cam-xxxxxxxxxxxx` (flux principal)
//! et éventuellement `cam-xxxxxxxxxxxx-sub` (flux secondaire pour la grille).
//! En mode transcodage, la source est publiée sur `…-src` et FFmpeg (à la
//! demande uniquement) republie un flux H.264 sur le chemin consulté.
//!
//! Enregistrement sur événement : le chemin `…-rec` lit le flux principal via
//! le serveur RTSP interne et l'enregistre. Il reste en veille (« à la
//! demande », sans lecteur) et n'est activé que pendant un événement : la
//! caméra n'est donc sollicitée que pendant l'enregistrement, et les lecteurs
//! du flux en direct ne sont pas perturbés.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{MediaMtxConfig, Secret};

/// Port du serveur RTSP interne de MediaMTX (`rtspAddress` de mediamtx.yml).
pub const INTERNAL_RTSP_PORT: u16 = 8554;
/// Dossier des enregistrements dans le conteneur MediaMTX (volume dédié).
pub const RECORD_PATH: &str = "/recordings/%path/%Y-%m-%d_%H-%M-%S-%f";

#[derive(Clone)]
pub struct MediaMtxClient {
    http: reqwest::Client,
    base: String,
    playback_base: String,
    rtsp_base: String,
    user: Option<String>,
    password: Option<Secret>,
}

/// Plage enregistrée renvoyée par le serveur de relecture.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct RecordedSpan {
    pub start: DateTime<Utc>,
    pub duration: f64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transcode {
    None,
    H264p720,
    H264p1080,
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

fn stream_specs(path: &str, url: &str, transcode: Transcode, always_on: bool, is_sub: bool) -> Vec<PathSpec> {
    match transcode {
        Transcode::None => vec![PathSpec {
            name: path.to_string(),
            conf: source_conf(url, !always_on),
        }],
        t => {
            let src = format!("{path}-src");
            let (height, bitrate) = match (t, is_sub) {
                (_, true) => (None, 800),
                (Transcode::H264p1080, false) => (Some(1080), 4500),
                _ => (Some(720), 2500),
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
                        "runOnDemand": ffmpeg_command(&src, height, bitrate),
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
pub struct RecordingSpec {
    /// Enregistrement en cours : la source du chemin `…-rec` est démarrée.
    pub active: bool,
    pub retention_days: u32,
}

pub fn recording_path(path_name: &str) -> String {
    format!("{path_name}-rec")
}

/// Chemins MediaMTX d'une caméra (URL contenant les identifiants éventuels).
pub fn build_path_specs(
    path_name: &str,
    main_url: &str,
    sub_url: Option<&str>,
    transcode: Transcode,
    always_on: bool,
    recording: Option<RecordingSpec>,
) -> Vec<PathSpec> {
    let mut specs = stream_specs(path_name, main_url, transcode, always_on, false);
    if let Some(sub) = sub_url {
        specs.extend(stream_specs(&format!("{path_name}-sub"), sub, transcode, false, true));
    }
    if let Some(rec) = recording {
        // Même flux que le direct (H.264 si transcodé) : relecture dans le navigateur.
        specs.push(PathSpec {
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
        });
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
    fn recording_path_reads_the_live_view_only_during_events() {
        let idle = RecordingSpec {
            active: false,
            retention_days: 7,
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
