//! Notifications push vers le téléphone : ntfy (auto-hébergé ou ntfy.sh),
//! Gotify ou bot Telegram.
//!
//! Les notifications sont transmises par une file bornée à une tâche de fond
//! qui effectue l'envoi (un nouvel essai en cas d'échec). Le jeton d'accès est
//! chiffré en base et n'apparaît jamais dans les journaux : les erreurs HTTP
//! sont rapportées sans URL (le jeton Telegram fait partie de l'URL).
//!
//! Protection SSRF : l'adresse d'un serveur ntfy/Gotify est résolue puis
//! vérifiée à chaque envoi (adresse publique, ou réseau autorisé pour un
//! serveur du réseau local) et la connexion est épinglée sur l'adresse
//! vérifiée ; les redirections ne sont pas suivies.

use std::{sync::RwLock, time::Duration};

use chrono::{DateTime, Utc};
use reqwest::{
    Method,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    alerts::{Notification, NotificationKind, Notifier},
    crypto::{self, base64},
    error::{AppError, AppResult, FieldError},
    events::{Category, Severity},
    netguard::{NetworkPolicy, is_valid_hostname},
    settings::{NotificationSettings, PushProvider, PushSettings},
    state::AppState,
};

/// Clé du jeton d'accès dans la table des secrets.
pub const TOKEN_SECRET_KEY: &str = "notifications:push_token";
const TELEGRAM_API: &str = "https://api.telegram.org";
const QUEUE_CAPACITY: usize = 64;

#[derive(Debug, Clone, Default, Serialize)]
pub struct PushStatus {
    pub sent: u64,
    pub failed: u64,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
}

impl PushStatus {
    /// Met à jour l'état ; renvoie l'état précédent (en échec ou non).
    pub fn record(&mut self, result: &Result<(), String>) -> bool {
        let was_failing = self.last_error.is_some();
        let now = Utc::now();
        match result {
            Ok(()) => {
                self.sent += 1;
                self.last_success_at = Some(now);
                self.last_error = None;
                self.last_error_at = None;
            }
            Err(e) => {
                self.failed += 1;
                self.last_error = Some(e.clone());
                self.last_error_at = Some(now);
            }
        }
        was_failing
    }
}

pub struct PushService {
    tx: mpsc::Sender<Notification>,
    status: RwLock<PushStatus>,
}

impl PushService {
    pub fn new() -> (Self, mpsc::Receiver<Notification>) {
        let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
        (
            Self {
                tx,
                status: RwLock::new(PushStatus::default()),
            },
            rx,
        )
    }

    pub fn status(&self) -> PushStatus {
        self.status.read().expect("verrou push").clone()
    }

    /// Met à jour l'état ; renvoie l'état précédent (succès ou échec).
    fn record(&self, result: &Result<(), String>) -> bool {
        self.status.write().expect("verrou push").record(result)
    }
}

/// Canal push branché sur [`crate::alerts::dispatch`].
pub struct PushNotifier(pub std::sync::Arc<PushService>);

impl Notifier for PushNotifier {
    fn name(&self) -> &'static str {
        "push"
    }
    fn accepts(&self, prefs: &NotificationSettings, notification: &Notification) -> bool {
        let p = &prefs.push;
        p.enabled
            && notification.severity >= p.min_severity
            && (notification.kind != NotificationKind::Resolved || p.send_resolved)
    }
    fn notify(&self, notification: &Notification) {
        if self.0.tx.try_send(notification.clone()).is_err() {
            tracing::warn!("file des notifications push saturée : notification abandonnée");
        }
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Adresse d'un serveur ntfy ou Gotify : http(s), sans identifiants ni
/// paramètres (le jeton est un secret distinct).
pub fn validate_server_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|_| "adresse invalide (ex. : https://ntfy.sh)".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("seuls http:// et https:// sont acceptés".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("identifiants interdits dans l'adresse : utilisez le jeton d'accès".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("adresse sans paramètres attendue".into());
    }
    match url.host_str() {
        Some(host) if is_valid_hostname(host.trim_matches(|c| c == '[' || c == ']')) => Ok(url),
        _ => Err("nom d'hôte invalide".into()),
    }
}

/// Serveur ntfy/Gotify : adresse publique ou réseau autorisé (SSRF).
pub async fn check_server(network: &NetworkPolicy, p: &PushSettings) -> AppResult<()> {
    let Some(raw) = p.server_url.as_deref().filter(|u| !u.trim().is_empty()) else {
        return Ok(());
    };
    let url = validate_server_url(raw).map_err(|e| AppError::field("push.server_url", e))?;
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(|c| c == '[' || c == ']');
    network
        .resolve_outbound(host, url.port_or_known_default().unwrap_or(443))
        .await
        .map_err(|e| AppError::field("push.server_url", e))?;
    Ok(())
}

fn valid_topic(topic: &str) -> bool {
    (1..=64).contains(&topic.len()) && topic.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_chat_id(chat: &str) -> bool {
    let numeric = chat.strip_prefix('-').unwrap_or(chat);
    (!numeric.is_empty() && numeric.len() <= 20 && numeric.chars().all(|c| c.is_ascii_digit()))
        || chat.strip_prefix('@').is_some_and(|name| {
            (5..=32).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

pub fn validate_settings(p: &PushSettings) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if p.min_severity == Severity::Debug {
        errors.push(FieldError::new("push.min_severity", "niveau trop bas"));
    }
    if let Some(url) = p.server_url.as_deref().filter(|u| !u.trim().is_empty()) {
        if let Err(e) = validate_server_url(url) {
            errors.push(FieldError::new("push.server_url", e));
        }
    }
    if let Some(topic) = &p.topic {
        if !topic.is_empty() && !valid_topic(topic) {
            errors.push(FieldError::new(
                "push.topic",
                "1 à 64 caractères parmi lettres, chiffres, - et _",
            ));
        }
    }
    if let Some(chat) = &p.chat_id {
        if !chat.is_empty() && !valid_chat_id(chat) {
            errors.push(FieldError::new(
                "push.chat_id",
                "identifiant numérique (ex. : 123456789) ou @nom_du_canal",
            ));
        }
    }
    if p.enabled {
        let has = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        match p.provider {
            PushProvider::Ntfy | PushProvider::Gotify if !has(&p.server_url) => errors.push(FieldError::new(
                "push.server_url",
                "adresse du serveur requise (ex. : https://ntfy.sh)",
            )),
            _ => {}
        }
        if p.provider == PushProvider::Ntfy && !has(&p.topic) {
            errors.push(FieldError::new("push.topic", "sujet ntfy requis"));
        }
        if p.provider == PushProvider::Telegram && !has(&p.chat_id) {
            errors.push(FieldError::new("push.chat_id", "destinataire Telegram requis"));
        }
    }
    errors
}

// ---------------------------------------------------------------------------
// Construction et envoi
// ---------------------------------------------------------------------------

/// Corps d'une requête push.
#[derive(Debug, PartialEq)]
pub enum PushBody {
    Json(Value),
    /// Corps brut : photo jointe (ntfy) ou formulaire multipart (Telegram).
    Raw {
        content_type: String,
        data: Vec<u8>,
    },
}

/// Requête HTTP prête à être envoyée (fonction pure, testable).
#[derive(Debug, PartialEq)]
pub struct PushRequest {
    pub method: Method,
    pub url: Url,
    pub headers: Vec<(&'static str, String)>,
    pub body: PushBody,
    /// Hôte choisi par l'utilisateur : soumis au contrôle SSRF.
    pub user_host: bool,
}

fn emoji(n: &Notification) -> &'static str {
    match (n.kind, n.severity) {
        (NotificationKind::Resolved, _) => "✅",
        (_, Severity::Error | Severity::Critical) => "🚨",
        (_, Severity::Warning) => "⚠️",
        _ => "ℹ️",
    }
}

/// Le service peut-il recevoir la photo jointe ?
pub fn supports_images(provider: PushProvider) -> bool {
    matches!(provider, PushProvider::Ntfy | PushProvider::Telegram)
}

/// Formulaire `multipart/form-data` : champs texte puis photo JPEG.
fn multipart(fields: &[(&str, String)], file_field: &str, image: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("shd-{}", crypto::to_hex(&crypto::random_bytes::<12>()));
    let mut body = Vec::with_capacity(image.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"photo.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(image);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn build_request(p: &PushSettings, token: Option<&str>, n: &Notification) -> Result<PushRequest, String> {
    let resolved = n.kind == NotificationKind::Resolved;
    match p.provider {
        PushProvider::Ntfy => {
            let mut url = validate_server_url(p.server_url.as_deref().unwrap_or_default())?;
            // Publication JSON à la racine du serveur (éventuellement sous un préfixe).
            let root = format!("{}/", url.path().trim_end_matches('/'));
            url.set_path(&root);
            let topic = p
                .topic
                .as_deref()
                .filter(|t| valid_topic(t))
                .ok_or("sujet ntfy invalide")?;
            let priority = match n.severity {
                _ if resolved => 2,
                Severity::Error | Severity::Critical => 5,
                Severity::Warning => 4,
                _ => 3,
            };
            let tag = match n.severity {
                _ if resolved => "white_check_mark",
                Severity::Error | Severity::Critical => "rotating_light",
                Severity::Warning => "warning",
                _ => "information_source",
            };
            let headers = match token.filter(|t| !t.is_empty()) {
                // « utilisateur:mot de passe » ou jeton d'accès ntfy (tk_...).
                Some(t) if t.contains(':') => vec![("authorization", format!("Basic {}", base64(t.as_bytes())))],
                Some(t) => vec![("authorization", format!("Bearer {t}"))],
                None => vec![],
            };
            if let Some(image) = &n.image {
                // Photo en pièce jointe : corps brut, texte en paramètres d'URL.
                url.set_path(&format!("{root}{topic}"));
                url.query_pairs_mut()
                    .append_pair("title", &n.title)
                    .append_pair("message", &n.message)
                    .append_pair("priority", &priority.to_string())
                    .append_pair("tags", tag)
                    .append_pair("filename", "photo.jpg");
                return Ok(PushRequest {
                    method: Method::PUT,
                    url,
                    headers,
                    body: PushBody::Raw {
                        content_type: "image/jpeg".into(),
                        data: image.to_vec(),
                    },
                    user_host: true,
                });
            }
            Ok(PushRequest {
                method: Method::POST,
                url,
                headers,
                body: PushBody::Json(
                    json!({ "topic": topic, "title": n.title, "message": n.message, "priority": priority, "tags": [tag] }),
                ),
                user_host: true,
            })
        }
        PushProvider::Gotify => {
            let token = token
                .filter(|t| !t.is_empty())
                .ok_or("jeton d'application Gotify requis")?;
            let mut url = validate_server_url(p.server_url.as_deref().unwrap_or_default())?;
            let path = format!("{}/message", url.path().trim_end_matches('/'));
            url.set_path(&path);
            let priority = match n.severity {
                _ if resolved => 2,
                Severity::Critical => 10,
                Severity::Error => 8,
                Severity::Warning => 6,
                _ => 4,
            };
            Ok(PushRequest {
                method: Method::POST,
                url,
                headers: vec![("x-gotify-key", token.to_string())],
                body: PushBody::Json(json!({ "title": n.title, "message": n.message, "priority": priority })),
                user_host: true,
            })
        }
        PushProvider::Telegram => {
            let token = token.filter(|t| !t.is_empty()).ok_or("jeton du bot Telegram requis")?;
            if !token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '_' || c == '-')
            {
                return Err("jeton du bot Telegram invalide".into());
            }
            let chat = p
                .chat_id
                .as_deref()
                .filter(|c| valid_chat_id(c))
                .ok_or("destinataire Telegram invalide")?;
            let text = format!("{} {}\n{}", emoji(n), n.title, n.message);
            if let Some(image) = &n.image {
                // Légende limitée à 1024 caractères par Telegram.
                let caption: String = text.chars().take(1024).collect();
                let (content_type, data) =
                    multipart(&[("chat_id", chat.to_string()), ("caption", caption)], "photo", image);
                let url = Url::parse(&format!("{TELEGRAM_API}/bot{token}/sendPhoto")).map_err(|e| e.to_string())?;
                return Ok(PushRequest {
                    method: Method::POST,
                    url,
                    headers: vec![],
                    body: PushBody::Raw { content_type, data },
                    user_host: false,
                });
            }
            let chat: Value = chat
                .parse::<i64>()
                .map(Value::from)
                .unwrap_or_else(|_| Value::from(chat));
            let url = Url::parse(&format!("{TELEGRAM_API}/bot{token}/sendMessage")).map_err(|e| e.to_string())?;
            Ok(PushRequest {
                method: Method::POST,
                url,
                headers: vec![],
                body: PushBody::Json(json!({
                    "chat_id": chat,
                    "text": text,
                    "disable_web_page_preview": true,
                })),
                user_host: false,
            })
        }
    }
}

/// Message d'erreur renvoyé par le service (sans jamais inclure l'URL).
fn describe_failure(status: reqwest::StatusCode, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            ["description", "error", "errorDescription", "message"]
                .iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_string))
        })
        .unwrap_or_else(|| body.chars().take(160).collect());
    match status.as_u16() {
        401 | 403 => format!("accès refusé par le service ({status}) : vérifiez le jeton. {detail}"),
        _ => format!("le service a répondu {status} : {detail}"),
    }
}

pub async fn send(
    network: &NetworkPolicy,
    p: &PushSettings,
    token: Option<&str>,
    n: &Notification,
) -> Result<(), String> {
    let request = build_request(p, token, n)?;
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")));
    if request.user_host {
        let host = request.url.host_str().ok_or("adresse sans hôte")?.to_string();
        let port = request.url.port_or_known_default().unwrap_or(443);
        let addrs = network
            .resolve_outbound(host.trim_matches(|c| c == '[' || c == ']'), port)
            .await?;
        builder = builder.resolve(&host, addrs[0]);
    }
    let client = builder.build().map_err(|e| format!("client HTTP : {e}"))?;
    let mut headers = HeaderMap::new();
    for (name, value) in &request.headers {
        let value = HeaderValue::from_str(value).map_err(|_| "jeton contenant des caractères invalides".to_string())?;
        let name = if *name == "authorization" {
            AUTHORIZATION
        } else {
            HeaderName::from_static(name)
        };
        headers.insert(name, value);
    }
    let builder = client.request(request.method, request.url).headers(headers);
    let builder = match request.body {
        PushBody::Json(body) => builder.json(&body),
        PushBody::Raw { content_type, data } => builder.header(CONTENT_TYPE, content_type).body(data),
    };
    let resp = builder.send().await.map_err(|e| {
        if e.is_timeout() {
            "service de notification : délai dépassé".to_string()
        } else if e.is_connect() {
            "service de notification injoignable".to_string()
        } else {
            format!("service de notification : {}", e.without_url())
        }
    })?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let body = resp.text().await.unwrap_or_default();
    Err(describe_failure(status, &body))
}

pub async fn load_token(app: &AppState) -> Result<Option<String>, String> {
    crypto::get_secret(&app.db, &app.crypto, TOKEN_SECRET_KEY)
        .await
        .map_err(|e| format!("jeton illisible : {e}"))
}

/// Tâche d'envoi : un nouvel essai après 5 s, puis abandon (journalisé au
/// premier échec d'une série, ainsi qu'au rétablissement). Une photo refusée
/// par le service (pièces jointes désactivées sur le serveur ntfy…) est
/// abandonnée au profit du texte seul.
pub async fn run_push_sender(app: AppState, mut rx: mpsc::Receiver<Notification>, shutdown: CancellationToken) {
    loop {
        let mut notification = tokio::select! {
            n = rx.recv() => match n { Some(n) => n, None => return },
            _ = shutdown.cancelled() => return,
        };
        let settings = app.settings.get().notifications.push;
        if !settings.enabled {
            continue;
        }
        if !supports_images(settings.provider) {
            notification.image = None;
        }
        let mut result = match load_token(&app).await {
            Ok(token) => {
                let mut result = send(&app.network, &settings, token.as_deref(), &notification).await;
                if let (Err(e), Some(_)) = (&result, &notification.image) {
                    tracing::warn!(erreur = %e, "photo refusée par le service : envoi du texte seul");
                    notification.image = None;
                    result = send(&app.network, &settings, token.as_deref(), &notification).await;
                }
                result
            }
            Err(e) => Err(e),
        };
        if result.is_err() {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = shutdown.cancelled() => return,
            }
            let token = load_token(&app).await.ok().flatten();
            result = send(&app.network, &settings, token.as_deref(), &notification).await;
        }
        let was_failing = app.push.record(&result);
        match &result {
            Err(e) if !was_failing => {
                app.events
                    .warn(Category::System, "push", format!("Notification push non envoyée : {e}"))
            }
            Err(e) => tracing::warn!(erreur = %e, "notification push non envoyée"),
            Ok(()) if was_failing => {
                app.events
                    .info(Category::System, "push", "Notifications push de nouveau envoyées")
            }
            Ok(()) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn notification(kind: NotificationKind, severity: Severity) -> Notification {
        Notification {
            kind,
            title: "Nouvelle alerte".into(),
            message: "Température trop basse — « Chambre » : 16.2 °C".into(),
            severity,
            alert_id: None,
            ts: Utc::now(),
            image: None,
        }
    }

    fn ntfy() -> PushSettings {
        PushSettings {
            enabled: true,
            provider: PushProvider::Ntfy,
            server_url: Some("https://ntfy.sh".into()),
            topic: Some("maison-alertes".into()),
            ..PushSettings::default()
        }
    }

    impl PushRequest {
        fn json(&self) -> &Value {
            match &self.body {
                PushBody::Json(v) => v,
                PushBody::Raw { .. } => panic!("corps JSON attendu"),
            }
        }
    }

    fn with_photo(mut n: Notification) -> Notification {
        n.image = Some(std::sync::Arc::from(&[0xFF_u8, 0xD8, 0xFF, 0xE0][..]));
        n.title = "Mouvement".into();
        n.message = "Entrée : quelqu'un & co".into();
        n
    }

    #[test]
    fn ntfy_photo_is_uploaded_as_attachment() {
        let r = build_request(
            &ntfy(),
            None,
            &with_photo(notification(NotificationKind::Automation, Severity::Warning)),
        )
        .unwrap();
        assert_eq!(r.method, Method::PUT);
        assert_eq!(r.url.path(), "/maison-alertes");
        let query: HashMap<String, String> = r.url.query_pairs().into_owned().collect();
        assert_eq!(query["message"], "Entrée : quelqu'un & co");
        assert_eq!(query["filename"], "photo.jpg");
        assert_eq!(query["priority"], "4");
        assert_eq!(
            r.body,
            PushBody::Raw {
                content_type: "image/jpeg".into(),
                data: vec![0xFF, 0xD8, 0xFF, 0xE0]
            }
        );
    }

    #[test]
    fn telegram_photo_uses_send_photo_multipart() {
        let settings = PushSettings {
            enabled: true,
            provider: PushProvider::Telegram,
            chat_id: Some("123456789".into()),
            ..PushSettings::default()
        };
        let r = build_request(
            &settings,
            Some("123:ABC_def"),
            &with_photo(notification(NotificationKind::Automation, Severity::Warning)),
        )
        .unwrap();
        assert!(r.url.path().ends_with("/sendPhoto"));
        let PushBody::Raw { content_type, data } = &r.body else {
            panic!("formulaire attendu")
        };
        let boundary = content_type.strip_prefix("multipart/form-data; boundary=").unwrap();
        let text = String::from_utf8_lossy(data);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.contains("name=\"chat_id\"\r\n\r\n123456789\r\n"));
        assert!(text.contains("name=\"caption\"\r\n\r\n⚠️ Mouvement\nEntrée"));
        assert!(text.contains("name=\"photo\"; filename=\"photo.jpg\"\r\nContent-Type: image/jpeg"));
        assert!(text.ends_with(&format!("\r\n--{boundary}--\r\n")));
        assert!(!supports_images(PushProvider::Gotify));
    }

    #[test]
    fn ntfy_request_uses_json_publishing() {
        let r = build_request(
            &ntfy(),
            Some("tk_abc"),
            &notification(NotificationKind::Alert, Severity::Critical),
        )
        .unwrap();
        assert_eq!(r.url.as_str(), "https://ntfy.sh/");
        assert_eq!(r.json()["topic"], "maison-alertes");
        assert_eq!(r.json()["priority"], 5);
        assert_eq!(r.headers, vec![("authorization", "Bearer tk_abc".to_string())]);
        assert!(r.user_host);
        let basic = build_request(
            &ntfy(),
            Some("moi:secret"),
            &notification(NotificationKind::Resolved, Severity::Warning),
        )
        .unwrap();
        assert_eq!(basic.headers[0].1, "Basic bW9pOnNlY3JldA==");
        assert_eq!(basic.json()["priority"], 2, "résolution : priorité basse");
        let anonymous = build_request(&ntfy(), None, &notification(NotificationKind::Alert, Severity::Info)).unwrap();
        assert!(anonymous.headers.is_empty());
    }

    #[test]
    fn gotify_and_telegram_require_a_token() {
        let gotify = PushSettings {
            provider: PushProvider::Gotify,
            server_url: Some("http://192.168.1.20:8070/gotify/".into()),
            ..ntfy()
        };
        let n = notification(NotificationKind::Alert, Severity::Warning);
        assert!(build_request(&gotify, None, &n).is_err());
        let r = build_request(&gotify, Some("AbC.123"), &n).unwrap();
        assert_eq!(r.url.as_str(), "http://192.168.1.20:8070/gotify/message");
        assert_eq!(r.headers, vec![("x-gotify-key", "AbC.123".to_string())]);

        let telegram = PushSettings {
            provider: PushProvider::Telegram,
            chat_id: Some("-100123".into()),
            ..ntfy()
        };
        assert!(build_request(&telegram, None, &n).is_err());
        assert!(
            build_request(&telegram, Some("12:ab/../x"), &n).is_err(),
            "jeton injecté dans l'URL"
        );
        let r = build_request(&telegram, Some("123456:ABC-def_g"), &n).unwrap();
        assert_eq!(r.url.host_str(), Some("api.telegram.org"));
        assert_eq!(r.json()["chat_id"], -100123);
        assert!(r.json()["text"].as_str().unwrap().starts_with("⚠️ Nouvelle alerte\n"));
        assert!(!r.user_host);
    }

    #[test]
    fn server_urls_are_strictly_validated() {
        assert!(validate_server_url("https://ntfy.sh").is_ok());
        assert!(validate_server_url("http://192.168.1.20:8080").is_ok());
        for bad in [
            "ftp://x.y",
            "https://u:p@ntfy.sh",
            "https://ntfy.sh/?a=b",
            "pas une url",
            "file:///etc/passwd",
        ] {
            assert!(validate_server_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn channel_filters_by_severity_and_resolution() {
        let (service, _rx) = PushService::new();
        let notifier = PushNotifier(std::sync::Arc::new(service));
        let mut prefs = NotificationSettings::default();
        let alert = notification(NotificationKind::Alert, Severity::Warning);
        assert!(!notifier.accepts(&prefs, &alert), "canal désactivé");
        prefs.push = ntfy();
        assert!(notifier.accepts(&prefs, &alert));
        assert!(!notifier.accepts(&prefs, &notification(NotificationKind::Alert, Severity::Info)));
        prefs.push.send_resolved = false;
        assert!(!notifier.accepts(&prefs, &notification(NotificationKind::Resolved, Severity::Error)));
    }

    #[test]
    fn errors_never_contain_the_token() {
        let msg = describe_failure(
            reqwest::StatusCode::UNAUTHORIZED,
            r#"{"ok":false,"description":"Unauthorized"}"#,
        );
        assert!(msg.contains("Unauthorized") && msg.contains("jeton"));
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
