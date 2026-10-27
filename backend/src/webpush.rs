//! Notifications Web Push vers les navigateurs et l'application installée
//! (RFC 8030) : contenu chiffré de bout en bout (RFC 8291, `aes128gcm`) et
//! authentification du serveur par VAPID (RFC 8292).
//!
//! Chaque appareil s'abonne depuis l'interface (connexion HTTPS exigée par les
//! navigateurs). Le service push du navigateur (Google, Mozilla, Apple,
//! Microsoft) relaie le message sans pouvoir le lire. La clé privée VAPID est
//! générée au premier usage et chiffrée en base comme les autres secrets ; si
//! elle devient illisible (`APP_SECRET_KEY` modifiée), une nouvelle clé est
//! générée et les abonnements, liés à l'ancienne, sont supprimés.
//!
//! Protection SSRF : l'adresse d'un abonnement doit être en HTTPS sur un nom
//! d'hôte, résolu à chaque envoi vers des adresses publiques uniquement ; la
//! connexion est épinglée sur l'adresse vérifiée et les redirections ne sont
//! pas suivies.

use std::{
    sync::{Arc, RwLock},
    time::Duration,
};

use aes_gcm::{Aes128Gcm, KeyInit, Nonce, aead::Aead};
use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdh::diffie_hellman,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToEncodedPoint,
};
use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use sqlx::{FromRow, PgPool};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use uuid::Uuid;

use crate::{
    alerts::{Notification, NotificationKind, Notifier},
    auth::AuthUser,
    crypto,
    error::{AppError, AppResult, FieldError, Validator},
    events::{Category, Severity},
    netguard::is_valid_hostname,
    push::PushStatus,
    settings::NotificationSettings,
    state::AppState,
};

/// Clé privée VAPID dans la table des secrets.
pub const VAPID_SECRET_KEY: &str = "notifications:vapid_private_key";
/// Contact du serveur d'application transmis aux services push (RFC 8292).
const VAPID_SUBJECT: &str = "https://github.com/kosni68/smart-home-dashboard";
const QUEUE_CAPACITY: usize = 64;
/// Taille d'enregistrement annoncée : le message tient en un seul enregistrement.
const RECORD_SIZE: u32 = 4096;
/// Conservation du message par le service push si l'appareil est éteint.
const TTL_SECONDS: u32 = 24 * 3600;
const MAX_SUBSCRIPTIONS_PER_USER: i64 = 20;
const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 600;

// ---------------------------------------------------------------------------
// Base64url (RFC 4648 §5), format des clés et des jetons Web Push
// ---------------------------------------------------------------------------

pub fn b64url_encode(input: &[u8]) -> String {
    crypto::base64(input)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// Décode le base64url (ou le base64 standard), avec ou sans remplissage.
pub fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in input.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// VAPID et chiffrement
// ---------------------------------------------------------------------------

pub struct VapidKeys {
    signing: SigningKey,
    /// Clé publique non compressée (65 octets) en base64url : la
    /// `applicationServerKey` des abonnements.
    pub public_key: String,
}

impl VapidKeys {
    fn generate() -> Self {
        loop {
            if let Ok(keys) = Self::from_private_bytes(&crypto::random_bytes::<32>()) {
                return keys;
            }
        }
    }

    fn from_private_bytes(bytes: &[u8]) -> Result<Self, String> {
        let secret = SecretKey::from_slice(bytes).map_err(|_| "clé privée VAPID invalide".to_string())?;
        Ok(Self {
            public_key: b64url_encode(secret.public_key().to_encoded_point(false).as_bytes()),
            signing: SigningKey::from(&secret),
        })
    }

    /// En-tête `Authorization` (RFC 8292) pour l'origine du service push.
    pub fn authorization(&self, audience: &str, expires_at: i64) -> String {
        let header = b64url_encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = json!({ "aud": audience, "exp": expires_at, "sub": VAPID_SUBJECT });
        let unsigned = format!("{header}.{}", b64url_encode(claims.to_string().as_bytes()));
        let signature: Signature = self.signing.sign(unsigned.as_bytes());
        format!(
            "vapid t={unsigned}.{}, k={}",
            b64url_encode(&signature.to_bytes()),
            self.public_key
        )
    }
}

/// Chiffre un message pour un abonnement (RFC 8291) avec une clé éphémère.
pub fn encrypt(ua_public: &[u8], auth_secret: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let ephemeral = loop {
        if let Ok(key) = SecretKey::from_slice(&crypto::random_bytes::<32>()) {
            break key;
        }
    };
    encrypt_with(
        &ephemeral,
        &crypto::random_bytes::<16>(),
        ua_public,
        auth_secret,
        plaintext,
    )
}

fn encrypt_with(
    as_secret: &SecretKey,
    salt: &[u8; 16],
    ua_public: &[u8],
    auth_secret: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    // Un seul enregistrement : délimiteur (1 octet) et étiquette GCM (16 octets).
    if plaintext.len() + 17 > RECORD_SIZE as usize {
        return Err("message trop long pour une notification Web Push".into());
    }
    let ua = PublicKey::from_sec1_bytes(ua_public).map_err(|_| "clé publique de l'appareil invalide".to_string())?;
    let ua_point = ua.to_encoded_point(false);
    let as_point = as_secret.public_key().to_encoded_point(false);
    let shared = diffie_hellman(as_secret.to_nonzero_scalar(), ua.as_affine());

    let mut key_info = Vec::with_capacity(144);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_point.as_bytes());
    key_info.extend_from_slice(as_point.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth_secret), shared.raw_secret_bytes())
        .expand(&key_info, &mut ikm)
        .map_err(|_| "dérivation de clé impossible".to_string())?;

    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .and_then(|()| prk.expand(b"Content-Encoding: nonce\0", &mut nonce))
        .map_err(|_| "dérivation de clé impossible".to_string())?;

    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02);
    let ciphertext = Aes128Gcm::new_from_slice(&cek)
        .map_err(|_| "clé de chiffrement invalide".to_string())?
        .encrypt(Nonce::from_slice(&nonce), padded.as_slice())
        .map_err(|_| "chiffrement impossible".to_string())?;

    let mut body = Vec::with_capacity(86 + ciphertext.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_point.len() as u8);
    body.extend_from_slice(as_point.as_bytes());
    body.extend_from_slice(&ciphertext);
    Ok(body)
}

/// Contenu transmis au service worker (`frontend/public/sw.js`).
fn payload(n: &Notification) -> Vec<u8> {
    let title: String = n.title.chars().take(MAX_TITLE_CHARS).collect();
    let body: String = n.message.chars().take(MAX_BODY_CHARS).collect();
    json!({
        "title": title,
        "body": body,
        // Rappels et résolution d'une alerte remplacent sa notification.
        "tag": n.alert_id.map(|id| format!("alert-{id}")),
        "url": if n.alert_id.is_some() { "/alerts" } else { "/" },
        "severity": n.severity,
        "resolved": n.kind == NotificationKind::Resolved,
        "ts": n.ts,
    })
    .to_string()
    .into_bytes()
}

fn urgency(severity: Severity) -> &'static str {
    match severity {
        Severity::Error | Severity::Critical => "high",
        _ => "normal",
    }
}

// ---------------------------------------------------------------------------
// Abonnements
// ---------------------------------------------------------------------------

/// Abonnement transmis par le navigateur (`PushSubscription.toJSON()`).
#[derive(Debug, Deserialize)]
pub struct SubscriptionInput {
    pub endpoint: String,
    pub keys: SubscriptionKeys,
}

#[derive(Debug, Deserialize)]
pub struct SubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug)]
pub struct ValidSubscription {
    endpoint: String,
    p256dh: String,
    auth: String,
}

/// Adresse d'abonnement : HTTPS sur un nom d'hôte, sans identifiants.
fn valid_endpoint(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else { return false };
    raw.len() <= 2048
        && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(url.host(), Some(Host::Domain(h)) if h.contains('.') && is_valid_hostname(h))
}

pub fn validate_subscription(input: &SubscriptionInput) -> Result<ValidSubscription, Vec<FieldError>> {
    let p256dh = b64url_decode(&input.keys.p256dh).filter(|k| k.len() == 65 && PublicKey::from_sec1_bytes(k).is_ok());
    let auth = b64url_decode(&input.keys.auth).filter(|a| a.len() == 16);
    let mut v = Validator::new();
    v.check(
        valid_endpoint(&input.endpoint),
        "endpoint",
        "adresse d'abonnement invalide (HTTPS attendu)",
    );
    v.check(p256dh.is_some(), "keys.p256dh", "clé publique de l'appareil invalide");
    v.check(auth.is_some(), "keys.auth", "secret d'authentification invalide");
    match (v.is_empty(), p256dh, auth) {
        (true, Some(p256dh), Some(auth)) => Ok(ValidSubscription {
            endpoint: input.endpoint.clone(),
            p256dh: b64url_encode(&p256dh),
            auth: b64url_encode(&auth),
        }),
        _ => Err(v.into_errors()),
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct SubscriptionView {
    pub id: Uuid,
    pub endpoint: String,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
}

const VIEW_COLUMNS: &str = "id, endpoint, user_agent, created_at, last_success_at, last_error, last_error_at";

pub async fn list_for_user(db: &PgPool, user_id: Uuid) -> Result<Vec<SubscriptionView>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {VIEW_COLUMNS} FROM web_push_subscriptions WHERE user_id = $1 ORDER BY created_at"
    ))
    .bind(user_id)
    .fetch_all(db)
    .await
}

/// Enregistre l'abonnement de l'appareil ; un abonnement existant (même
/// adresse) est rattaché au compte connecté.
pub async fn subscribe(
    db: &PgPool,
    user_id: Uuid,
    sub: &ValidSubscription,
    user_agent: Option<&str>,
) -> AppResult<SubscriptionView> {
    let others: i64 =
        sqlx::query_scalar("SELECT count(*) FROM web_push_subscriptions WHERE user_id = $1 AND endpoint <> $2")
            .bind(user_id)
            .bind(&sub.endpoint)
            .fetch_one(db)
            .await?;
    if others >= MAX_SUBSCRIPTIONS_PER_USER {
        return Err(AppError::Conflict(format!(
            "{MAX_SUBSCRIPTIONS_PER_USER} appareils maximum par compte : supprimez-en un"
        )));
    }
    let user_agent: Option<String> = user_agent.map(|ua| ua.chars().take(256).collect());
    Ok(sqlx::query_as(&format!(
        "INSERT INTO web_push_subscriptions (id, user_id, endpoint, p256dh, auth, user_agent)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (endpoint) DO UPDATE SET user_id = EXCLUDED.user_id, p256dh = EXCLUDED.p256dh,
             auth = EXCLUDED.auth, user_agent = EXCLUDED.user_agent, last_error = NULL, last_error_at = NULL
         RETURNING {VIEW_COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(&sub.endpoint)
    .bind(&sub.p256dh)
    .bind(&sub.auth)
    .bind(user_agent)
    .fetch_one(db)
    .await?)
}

/// Supprime un abonnement du compte (ou de n'importe quel compte pour un
/// administrateur).
pub async fn unsubscribe(db: &PgPool, id: Uuid, user: &AuthUser) -> AppResult<()> {
    let deleted = sqlx::query("DELETE FROM web_push_subscriptions WHERE id = $1 AND (user_id = $2 OR $3)")
        .bind(id)
        .bind(user.id)
        .bind(user.is_admin())
        .execute(db)
        .await?
        .rows_affected();
    if deleted == 0 {
        return Err(AppError::not_found("abonnement"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Service et envoi
// ---------------------------------------------------------------------------

pub struct WebPushService {
    tx: mpsc::Sender<Notification>,
    keys: Mutex<Option<Arc<VapidKeys>>>,
    status: RwLock<PushStatus>,
}

impl WebPushService {
    pub fn new() -> (Self, mpsc::Receiver<Notification>) {
        let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
        (
            Self {
                tx,
                keys: Mutex::new(None),
                status: RwLock::new(PushStatus::default()),
            },
            rx,
        )
    }

    pub fn status(&self) -> PushStatus {
        self.status.read().expect("verrou web push").clone()
    }
}

/// Clés VAPID : lues en base, ou générées au premier usage.
pub async fn vapid_keys(app: &AppState) -> anyhow::Result<Arc<VapidKeys>> {
    let mut cached = app.web_push.keys.lock().await;
    if let Some(keys) = cached.as_ref() {
        return Ok(keys.clone());
    }
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as("SELECT nonce, ciphertext FROM secrets WHERE key = $1")
        .bind(VAPID_SECRET_KEY)
        .fetch_optional(&app.db)
        .await?;
    let stored = row.map(|(nonce, ciphertext)| {
        app.crypto
            .decrypt(VAPID_SECRET_KEY, &nonce, &ciphertext)
            .ok()
            .and_then(|plain| b64url_decode(std::str::from_utf8(&plain).ok()?))
            .and_then(|bytes| VapidKeys::from_private_bytes(&bytes).ok())
    });
    let keys = match stored {
        Some(Some(keys)) => keys,
        missing_or_unreadable => {
            let keys = VapidKeys::generate();
            if missing_or_unreadable.is_some() {
                // Les abonnements existants sont liés à l'ancienne clé publique.
                sqlx::query("DELETE FROM web_push_subscriptions")
                    .execute(&app.db)
                    .await?;
                app.events.warn(
                    Category::Security,
                    "web_push",
                    "Clé VAPID illisible (APP_SECRET_KEY modifiée ?) : nouvelle clé générée, \
                     réactivez les notifications sur chaque appareil",
                );
            }
            crypto::put_secret(
                &app.db,
                &app.crypto,
                VAPID_SECRET_KEY,
                &b64url_encode(&keys.signing.to_bytes()),
            )
            .await?;
            keys
        }
    };
    let keys = Arc::new(keys);
    *cached = Some(keys.clone());
    Ok(keys)
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Delivered,
    /// Abonnement expiré ou révoqué par le navigateur : supprimé.
    Expired,
    Failed(String),
}

#[derive(FromRow)]
struct Target {
    id: Uuid,
    endpoint: String,
    p256dh: String,
    auth: String,
}

async fn deliver(app: &AppState, keys: &VapidKeys, target: &Target, payload: &[u8], urgency: &str) -> Outcome {
    let attempt = async {
        let url = Url::parse(&target.endpoint).map_err(|_| "adresse d'abonnement invalide".to_string())?;
        let host = url.host_str().ok_or("adresse sans hôte")?.to_string();
        let addrs = app
            .network
            .resolve_public(&host, url.port_or_known_default().unwrap_or(443))
            .await?;
        let ua_public = b64url_decode(&target.p256dh).ok_or("clé de l'appareil illisible")?;
        let auth = b64url_decode(&target.auth).ok_or("secret de l'appareil illisible")?;
        let body = encrypt(&ua_public, &auth, payload)?;
        let expires_at = Utc::now().timestamp() + 12 * 3600;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")))
            .resolve(&host, addrs[0])
            .build()
            .map_err(|e| format!("client HTTP : {e}"))?;
        client
            .post(url.clone())
            .header("TTL", TTL_SECONDS)
            .header("Urgency", urgency)
            .header(CONTENT_ENCODING, "aes128gcm")
            .header(CONTENT_TYPE, "application/octet-stream")
            .header(
                AUTHORIZATION,
                keys.authorization(&url.origin().ascii_serialization(), expires_at),
            )
            .body(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    format!("{host} : délai dépassé")
                } else {
                    format!("{host} injoignable")
                }
            })
            .map(|resp| (host, resp))
    };
    match attempt.await {
        Err(e) => Outcome::Failed(e),
        Ok((_, resp)) if resp.status().is_success() => Outcome::Delivered,
        Ok((_, resp)) if matches!(resp.status().as_u16(), 404 | 410) => Outcome::Expired,
        Ok((host, resp)) => {
            let status = resp.status();
            let detail: String = resp.text().await.unwrap_or_default().chars().take(160).collect();
            Outcome::Failed(format!("{host} a répondu {status} {}", detail.trim()))
        }
    }
}

/// Résultat d'un envoi à plusieurs appareils.
#[derive(Debug, Default)]
pub struct Report {
    pub delivered: usize,
    pub expired: usize,
    pub errors: Vec<String>,
}

impl Report {
    pub fn devices(&self) -> usize {
        self.delivered + self.expired + self.errors.len()
    }
}

/// Envoie la notification aux appareils abonnés des comptes actifs (ou du
/// seul compte indiqué) et met à jour l'état de chaque abonnement.
pub async fn broadcast(app: &AppState, n: &Notification, user_id: Option<Uuid>) -> anyhow::Result<Report> {
    let targets: Vec<Target> = sqlx::query_as(
        "SELECT s.id, s.endpoint, s.p256dh, s.auth FROM web_push_subscriptions s
         JOIN users u ON u.id = s.user_id
         WHERE u.enabled AND ($1::uuid IS NULL OR s.user_id = $1)",
    )
    .bind(user_id)
    .fetch_all(&app.db)
    .await?;
    let mut report = Report::default();
    if targets.is_empty() {
        return Ok(report);
    }
    let keys = vapid_keys(app).await?;
    let payload = payload(n);
    let urgency = urgency(n.severity);
    let outcomes = join_all(targets.iter().map(|t| deliver(app, &keys, t, &payload, urgency))).await;
    for (target, outcome) in targets.iter().zip(outcomes) {
        let query = match &outcome {
            Outcome::Delivered => sqlx::query(
                "UPDATE web_push_subscriptions SET last_success_at = now(), last_error = NULL, last_error_at = NULL
                 WHERE id = $1",
            )
            .bind(target.id),
            Outcome::Expired => sqlx::query("DELETE FROM web_push_subscriptions WHERE id = $1").bind(target.id),
            Outcome::Failed(e) => {
                sqlx::query("UPDATE web_push_subscriptions SET last_error = $2, last_error_at = now() WHERE id = $1")
                    .bind(target.id)
                    .bind(e)
            }
        };
        query.execute(&app.db).await?;
        match outcome {
            Outcome::Delivered => report.delivered += 1,
            Outcome::Expired => report.expired += 1,
            Outcome::Failed(e) => report.errors.push(e),
        }
    }
    Ok(report)
}

/// Canal Web Push branché sur [`crate::alerts::dispatch`].
pub struct WebPushNotifier(pub Arc<WebPushService>);

impl Notifier for WebPushNotifier {
    fn name(&self) -> &'static str {
        "web_push"
    }
    fn accepts(&self, prefs: &NotificationSettings, notification: &Notification) -> bool {
        let p = &prefs.web_push;
        p.enabled
            && notification.severity >= p.min_severity
            && (notification.kind != NotificationKind::Resolved || p.send_resolved)
    }
    fn notify(&self, notification: &Notification) {
        if self.0.tx.try_send(notification.clone()).is_err() {
            tracing::warn!("file des notifications Web Push saturée : notification abandonnée");
        }
    }
}

/// Tâche d'envoi (journalisée au premier échec d'une série, ainsi qu'au
/// rétablissement). Sans appareil abonné, rien n'est envoyé ni compté.
pub async fn run_web_push_sender(app: AppState, mut rx: mpsc::Receiver<Notification>, shutdown: CancellationToken) {
    loop {
        let notification = tokio::select! {
            n = rx.recv() => match n { Some(n) => n, None => return },
            _ = shutdown.cancelled() => return,
        };
        if !app.settings.get().notifications.web_push.enabled {
            continue;
        }
        let result = match broadcast(&app, &notification, None).await {
            Ok(report) if report.errors.is_empty() && report.delivered == 0 => continue,
            Ok(report) if report.errors.is_empty() => Ok(()),
            Ok(report) => Err(report.errors.join(" ; ")),
            Err(e) => Err(format!("{e:#}")),
        };
        let was_failing = app.web_push.status.write().expect("verrou web push").record(&result);
        match &result {
            Err(e) if !was_failing => app.events.warn(
                Category::System,
                "web_push",
                format!("Notification Web Push non envoyée : {e}"),
            ),
            Err(e) => tracing::warn!(erreur = %e, "notification Web Push non envoyée"),
            Ok(()) if was_failing => app.events.info(
                Category::System,
                "web_push",
                "Notifications Web Push de nouveau envoyées",
            ),
            Ok(()) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    use super::*;

    fn b64(s: &str) -> Vec<u8> {
        b64url_decode(&s.replace(char::is_whitespace, "")).unwrap()
    }

    /// RFC 8291, annexe A.
    #[test]
    fn encryption_matches_rfc8291_example() {
        let as_secret = SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let salt: [u8; 16] = b64("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let ua_public = b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4");
        let auth = b64("BTBZMqHH6r4Tts7J_aSIgg");
        let body = encrypt_with(
            &as_secret,
            &salt,
            &ua_public,
            &auth,
            b"When I grow up, I want to be a watermelon",
        )
        .unwrap();
        let header = b64("DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z 9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml
             mlMoZIIgDll6e3vCYLocInmYWAmS6Tlz AC8wEqKK6PBru3jl7A8");
        let ciphertext = b64("8pfeW0KbunFT06SuDKoJH9Ql87S1QUrd irN6GcG7sFz1y1sqLgVi1VhjVkHsUoEs
             bI_0LpXMuGvnzQ");
        assert_eq!(header.len(), 86);
        assert_eq!(&body[..86], header.as_slice());
        assert_eq!(&body[86..], ciphertext.as_slice());
    }

    #[test]
    fn oversized_or_invalid_messages_are_rejected() {
        let ua = SecretKey::from_slice(&[7u8; 32])
            .unwrap()
            .public_key()
            .to_encoded_point(false);
        assert!(encrypt(ua.as_bytes(), &[1u8; 16], &[b'a'; 4079]).is_ok());
        assert!(encrypt(ua.as_bytes(), &[1u8; 16], &[b'a'; 4080]).is_err());
        assert!(encrypt(&[4u8; 65], &[1u8; 16], b"x").is_err(), "point hors courbe");
    }

    #[test]
    fn base64url_roundtrip() {
        for len in 0..40 {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = b64url_encode(&data);
            assert!(!encoded.contains(['=', '+', '/']));
            assert_eq!(b64url_decode(&encoded).unwrap(), data);
        }
        assert_eq!(b64url_decode("+/8=").unwrap(), b64url_decode("-_8").unwrap());
        assert_eq!(b64url_decode("ab c"), None);
    }

    #[test]
    fn vapid_token_is_a_valid_es256_jwt() {
        let keys = VapidKeys::generate();
        let auth = keys.authorization("https://fcm.googleapis.com", 1_900_000_000);
        let (token, k) = auth
            .strip_prefix("vapid t=")
            .and_then(|rest| rest.split_once(", k="))
            .unwrap();
        assert_eq!(k, keys.public_key);
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&b64url_decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["exp"], 1_900_000_000);
        assert!(claims["sub"].as_str().unwrap().starts_with("https://"));
        let verifying = VerifyingKey::from_sec1_bytes(&b64url_decode(k).unwrap()).unwrap();
        let signature = Signature::from_slice(&b64url_decode(parts[2]).unwrap()).unwrap();
        assert!(
            verifying
                .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
                .is_ok()
        );
    }

    #[test]
    fn private_key_roundtrip() {
        let keys = VapidKeys::generate();
        let restored = VapidKeys::from_private_bytes(&keys.signing.to_bytes()).unwrap();
        assert_eq!(restored.public_key, keys.public_key);
        assert_eq!(b64url_decode(&keys.public_key).unwrap().len(), 65);
    }

    fn input(endpoint: &str, p256dh: &str, auth: &str) -> SubscriptionInput {
        SubscriptionInput {
            endpoint: endpoint.into(),
            keys: SubscriptionKeys {
                p256dh: p256dh.into(),
                auth: auth.into(),
            },
        }
    }

    #[test]
    fn subscriptions_are_strictly_validated() {
        let p256dh = VapidKeys::generate().public_key;
        let auth = b64url_encode(&[9u8; 16]);
        assert!(validate_subscription(&input("https://fcm.googleapis.com/fcm/send/abc", &p256dh, &auth)).is_ok());
        for endpoint in [
            "http://fcm.googleapis.com/x",
            "https://192.168.1.10/x",
            "https://[::1]/x",
            "https://localhost/x",
            "https://user:pass@push.example.com/x",
            "ftp://push.example.com/x",
            "pas une url",
        ] {
            let errors = validate_subscription(&input(endpoint, &p256dh, &auth)).unwrap_err();
            assert_eq!(errors[0].field, "endpoint", "{endpoint}");
        }
        let errors =
            validate_subscription(&input("https://push.example.com/x", "AAAA", &b64url_encode(&[1u8; 8]))).unwrap_err();
        let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["keys.p256dh", "keys.auth"]);
    }

    #[test]
    fn payload_is_compact_and_tagged_per_alert() {
        let id = Uuid::new_v4();
        let n = Notification {
            kind: NotificationKind::Resolved,
            title: "é".repeat(500),
            message: "€".repeat(5000),
            severity: Severity::Critical,
            alert_id: Some(id),
            ts: Utc::now(),
            image: None,
        };
        let bytes = payload(&n);
        assert!(bytes.len() + 17 <= RECORD_SIZE as usize, "{}", bytes.len());
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["tag"], format!("alert-{id}"));
        assert_eq!(v["url"], "/alerts");
        assert_eq!(v["resolved"], true);
        assert_eq!(urgency(n.severity), "high");
        assert_eq!(urgency(Severity::Info), "normal");
    }
}
