//! Authentification et autorisations.
//!
//! - Mots de passe hachés avec Argon2id.
//! - Sessions : jeton aléatoire de 256 bits dans un cookie `HttpOnly`,
//!   `SameSite=Strict` ; seul son condensat SHA-256 est stocké en base, ce qui
//!   permet la révocation (déconnexion, changement de mot de passe).
//! - Rôles : `admin` (configuration, commandes) et `viewer` (consultation).
//! - Double authentification facultative par compte ([`crate::totp`]).
//! - Mode kiosque optionnel : consultation sans connexion (lecture seule).
//! - Limitation des tentatives de connexion par adresse IP et identifiant.
//! - Protection CSRF : les requêtes modifiantes dont l'en-tête `Origin` ne
//!   correspond pas à l'hôte sont refusées.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{HeaderMap, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::{
    config::AppConfig,
    crypto::{random_token, sha256_hex},
    error::{AppError, AppResult, Validator},
    state::AppState,
};

pub const SESSION_COOKIE: &str = "shd_session";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Viewer => "viewer",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "admin" => Some(Self::Admin),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("hachage impossible : {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

pub fn validate_password(password: &str) -> Result<(), String> {
    let len = password.chars().count();
    if len < 12 {
        return Err("12 caractères minimum".into());
    }
    if len > 128 {
        return Err("128 caractères maximum".into());
    }
    Ok(())
}

pub fn validate_username(username: &str) -> Result<(), String> {
    let ok = (3..=64).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err("3 à 64 caractères parmi lettres, chiffres, point, tiret et soulignement".into())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub id: Uuid,
    pub username: String,
    pub role: Role,
    #[serde(skip)]
    pub session_id: Option<Uuid>,
}

impl AuthUser {
    pub fn anonymous() -> Self {
        Self {
            id: Uuid::nil(),
            username: "invité".into(),
            role: Role::Viewer,
            session_id: None,
        }
    }

    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    pub fn is_anonymous(&self) -> bool {
        self.session_id.is_none()
    }
}

pub fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

pub fn session_cookie(token: &str, max_age: Duration, secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}",
        max_age.as_secs(),
        if secure { "; Secure" } else { "" }
    )
}

/// Cookies `Secure` : imposés par `COOKIE_SECURE`, ou requête reçue en HTTPS
/// par le reverse proxy (en-tête `X-Forwarded-Proto`, si les en-têtes du proxy
/// sont autorisés). L'accès HTTP direct reste ainsi possible.
pub fn cookie_secure(headers: &HeaderMap, config: &AppConfig) -> bool {
    config.cookie_secure
        || (config.trust_proxy_headers
            && headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("https")))
}

pub fn clear_cookie(secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
        if secure { "; Secure" } else { "" }
    )
}

pub async fn create_session(
    db: &PgPool,
    user_id: Uuid,
    ttl: Duration,
    user_agent: Option<&str>,
    ip: Option<&str>,
) -> Result<(String, DateTime<Utc>), sqlx::Error> {
    let token = random_token();
    let expires_at = Utc::now() + chrono::Duration::from_std(ttl).unwrap_or(chrono::Duration::days(30));
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, expires_at, user_agent, ip) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(sha256_hex(&token))
    .bind(expires_at)
    .bind(user_agent.map(|s| s.chars().take(200).collect::<String>()))
    .bind(ip)
    .execute(db)
    .await?;
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(db)
        .await?;
    Ok((token, expires_at))
}

pub async fn session_user(db: &PgPool, token: &str) -> Result<Option<AuthUser>, sqlx::Error> {
    let row: Option<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "SELECT s.id, u.id, u.username, u.role FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > now() AND u.enabled",
    )
    .bind(sha256_hex(token))
    .fetch_optional(db)
    .await?;
    let Some((session_id, id, username, role)) = row else {
        return Ok(None);
    };
    // Mise à jour de l'activité au plus toutes les 5 minutes.
    sqlx::query(
        "UPDATE sessions SET last_seen_at = now() WHERE id = $1 AND last_seen_at < now() - interval '5 minutes'",
    )
    .bind(session_id)
    .execute(db)
    .await?;
    Ok(Some(AuthUser {
        id,
        username,
        role: Role::parse(&role).unwrap_or(Role::Viewer),
        session_id: Some(session_id),
    }))
}

pub async fn revoke_session(db: &PgPool, session_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(session_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn revoke_user_sessions(db: &PgPool, user_id: Uuid, except: Option<Uuid>) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND ($2::uuid IS NULL OR id <> $2)")
            .bind(user_id)
            .bind(except)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

async fn resolve(parts: &mut Parts, state: &AppState) -> AppResult<Option<AuthUser>> {
    if let Some(user) = parts.extensions.get::<AuthUser>() {
        return Ok(Some(user.clone()));
    }
    let Some(token) = read_cookie(&parts.headers, SESSION_COOKIE) else {
        return Ok(None);
    };
    if token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let user = session_user(&state.db, &token).await?;
    if let Some(u) = &user {
        parts.extensions.insert(u.clone());
    }
    Ok(user)
}

/// Utilisateur éventuellement connecté (jamais rejeté).
pub struct MaybeUser(pub Option<AuthUser>);
/// Adresse IP du client.
pub struct ClientIp(pub String);
/// Utilisateur connecté, ou invité si la consultation anonyme est autorisée.
pub struct Viewer(pub AuthUser);
/// Utilisateur connecté (tout rôle).
pub struct Authenticated(pub AuthUser);
/// Administrateur connecté.
pub struct Admin(pub AuthUser);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        Ok(Self(resolve(parts, state).await?))
    }
}

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        Ok(Self(client_ip(
            &parts.headers,
            state.config.trust_proxy_headers,
            parts.extensions.get::<ConnectInfo<SocketAddr>>(),
        )))
    }
}

impl FromRequestParts<AppState> for Viewer {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        match resolve(parts, state).await? {
            Some(user) => Ok(Self(user)),
            None if state.settings.get().security.anonymous_read => Ok(Self(AuthUser::anonymous())),
            None => Err(AppError::Unauthorized),
        }
    }
}

impl FromRequestParts<AppState> for Authenticated {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        resolve(parts, state).await?.map(Self).ok_or(AppError::Unauthorized)
    }
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        match resolve(parts, state).await? {
            Some(user) if user.is_admin() => Ok(Self(user)),
            Some(_) => Err(AppError::forbidden_admin()),
            None => Err(AppError::Unauthorized),
        }
    }
}

/// Limitation des tentatives de connexion (5 échecs → blocage 15 minutes).
#[derive(Default)]
pub struct LoginLimiter {
    attempts: Mutex<HashMap<String, (u32, Instant)>>,
}

impl LoginLimiter {
    const MAX_FAILURES: u32 = 5;
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    pub fn check(&self, key: &str) -> Result<(), Duration> {
        let mut map = self.attempts.lock().expect("verrou connexions");
        map.retain(|_, (_, since)| since.elapsed() < Self::WINDOW);
        match map.get(key) {
            Some((count, since)) if *count >= Self::MAX_FAILURES => Err(Self::WINDOW.saturating_sub(since.elapsed())),
            _ => Ok(()),
        }
    }

    pub fn record_failure(&self, key: &str) {
        let mut map = self.attempts.lock().expect("verrou connexions");
        let entry = map.entry(key.to_string()).or_insert((0, Instant::now()));
        entry.0 += 1;
    }

    pub fn reset(&self, key: &str) {
        self.attempts.lock().expect("verrou connexions").remove(key);
    }
}

/// Adresse du client (en-têtes du reverse proxy si autorisés).
pub fn client_ip(headers: &HeaderMap, trust_proxy: bool, connect: Option<&ConnectInfo<SocketAddr>>) -> String {
    if trust_proxy {
        let forwarded = headers.get("x-real-ip").and_then(|v| v.to_str().ok()).or_else(|| {
            headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
        });
        if let Some(ip) = forwarded.map(str::trim).filter(|s| !s.is_empty()) {
            return ip.chars().take(64).collect();
        }
    }
    connect
        .map(|c| c.0.ip().to_string())
        .unwrap_or_else(|| "inconnue".into())
}

/// Vérifie que l'origine d'une requête correspond à l'hôte servi.
pub fn origin_allowed(headers: &HeaderMap, config: &AppConfig) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true; // clients non navigateurs (curl, scripts)
    };
    if config.cors_allowed_origins.iter().any(|o| o == origin) {
        return true;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let origin_host = origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin);
    !host.is_empty() && origin_host.eq_ignore_ascii_case(host)
}

pub async fn origin_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe && !origin_allowed(req.headers(), &state.config) {
        return AppError::Forbidden("origine de la requête non autorisée".into()).into_response();
    }
    next.run(req).await
}

// ---------------------------------------------------------------------------
// Comptes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub username: String,
    pub role: String,
    pub enabled: bool,
    pub totp_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub password: String,
    pub role: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUser {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub password: Option<String>,
}

pub async fn list_users(db: &PgPool) -> Result<Vec<UserRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, username, role, enabled, totp_enabled, created_at, last_login_at FROM users ORDER BY username",
    )
    .fetch_all(db)
    .await
}

pub async fn create_user(db: &PgPool, input: NewUser) -> AppResult<UserRow> {
    let mut v = Validator::new();
    if let Err(e) = validate_username(&input.username) {
        v.add("username", e);
    }
    if let Err(e) = validate_password(&input.password) {
        v.add("password", e);
    }
    v.check(
        Role::parse(&input.role).is_some(),
        "role",
        "rôle inconnu (admin ou viewer)",
    );
    v.finish()?;
    let hash = hash_password(&input.password)?;
    Ok(sqlx::query_as(
        "INSERT INTO users (id, username, password_hash, role) VALUES ($1, $2, $3, $4)
         RETURNING id, username, role, enabled, totp_enabled, created_at, last_login_at",
    )
    .bind(Uuid::new_v4())
    .bind(&input.username)
    .bind(hash)
    .bind(&input.role)
    .fetch_one(db)
    .await?)
}

async fn other_active_admins(db: &PgPool, excluding: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM users WHERE role = 'admin' AND enabled AND id <> $1")
        .bind(excluding)
        .fetch_one(db)
        .await
}

pub async fn update_user(db: &PgPool, id: Uuid, input: UpdateUser) -> AppResult<UserRow> {
    let mut v = Validator::new();
    if let Some(role) = &input.role {
        v.check(Role::parse(role).is_some(), "role", "rôle inconnu (admin ou viewer)");
    }
    if let Some(password) = &input.password {
        if let Err(e) = validate_password(password) {
            v.add("password", e);
        }
    }
    v.finish()?;
    let demoting = input.role.as_deref().is_some_and(|r| r != "admin") || input.enabled == Some(false);
    if demoting {
        let current: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?;
        if current.as_deref() == Some("admin") && other_active_admins(db, id).await? == 0 {
            return Err(AppError::Conflict(
                "impossible de retirer le dernier administrateur actif".into(),
            ));
        }
    }
    let hash = input.password.as_deref().map(hash_password).transpose()?;
    let row: UserRow = sqlx::query_as(
        "UPDATE users SET role = COALESCE($2, role), enabled = COALESCE($3, enabled),
            password_hash = COALESCE($4, password_hash), updated_at = now()
         WHERE id = $1 RETURNING id, username, role, enabled, totp_enabled, created_at, last_login_at",
    )
    .bind(id)
    .bind(&input.role)
    .bind(input.enabled)
    .bind(&hash)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("utilisateur"))?;
    if hash.is_some() || input.enabled == Some(false) || demoting {
        revoke_user_sessions(db, id, None).await?;
    }
    Ok(row)
}

pub async fn delete_user(db: &PgPool, id: Uuid, actor: &AuthUser) -> AppResult<()> {
    if id == actor.id {
        return Err(AppError::Conflict(
            "vous ne pouvez pas supprimer votre propre compte".into(),
        ));
    }
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?;
    match role.as_deref() {
        None => return Err(AppError::not_found("utilisateur")),
        Some("admin") if other_active_admins(db, id).await? == 0 => {
            return Err(AppError::Conflict(
                "impossible de supprimer le dernier administrateur actif".into(),
            ));
        }
        _ => {}
    }
    crate::totp::disable(db, id).await?;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Crée le premier administrateur à partir de `ADMIN_INITIAL_PASSWORD`
/// (aucun mot de passe par défaut n'existe dans le code).
pub async fn bootstrap_admin(db: &PgPool, config: &AppConfig) -> anyhow::Result<bool> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(db).await?;
    if count > 0 {
        return Ok(false);
    }
    let Some(password) = &config.admin_initial_password else {
        tracing::warn!(
            "aucun compte utilisateur : définissez ADMIN_USERNAME et ADMIN_INITIAL_PASSWORD (12 caractères min.) puis redémarrez le backend"
        );
        return Ok(false);
    };
    validate_username(&config.admin_username).map_err(|e| anyhow::anyhow!("ADMIN_USERNAME invalide : {e}"))?;
    let hash = hash_password(password.expose())?;
    sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ($1, $2, $3, 'admin')")
        .bind(Uuid::new_v4())
        .bind(&config.admin_username)
        .bind(hash)
        .execute(db)
        .await?;
    tracing::info!(utilisateur = %config.admin_username, "compte administrateur initial créé (pensez à changer son mot de passe)");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn password_hashing_roundtrip() {
        let hash = hash_password("un mot de passe solide").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("un mot de passe solide", &hash));
        assert!(!verify_password("mauvais", &hash));
        assert!(!verify_password("x", "pas-un-hash"));
    }

    #[test]
    fn password_and_username_rules() {
        assert!(validate_password("court").is_err());
        assert!(validate_password("suffisamment-long").is_ok());
        assert!(validate_username("nico").is_ok());
        assert!(validate_username("a b").is_err());
        assert!(validate_username("ab").is_err());
    }

    #[test]
    fn cookie_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("theme=dark; shd_session=abc123; other=1"),
        );
        assert_eq!(read_cookie(&headers, SESSION_COOKIE).as_deref(), Some("abc123"));
        assert_eq!(read_cookie(&headers, "missing"), None);
    }

    #[test]
    fn session_cookie_flags() {
        let c = session_cookie("tok", Duration::from_secs(60), true);
        assert!(
            c.contains("HttpOnly") && c.contains("SameSite=Strict") && c.contains("Secure") && c.contains("Max-Age=60")
        );
        assert!(!session_cookie("tok", Duration::from_secs(60), false).contains("Secure"));
        assert!(clear_cookie(false).contains("Max-Age=0"));
    }

    #[test]
    fn login_limiter_blocks_after_failures() {
        let l = LoginLimiter::default();
        for _ in 0..5 {
            assert!(l.check("ip|user").is_ok());
            l.record_failure("ip|user");
        }
        assert!(l.check("ip|user").is_err());
        assert!(l.check("ip|other").is_ok());
        l.reset("ip|user");
        assert!(l.check("ip|user").is_ok());
    }

    fn cfg() -> AppConfig {
        AppConfig::from_lookup(|k| match k {
            "DATABASE_URL" => Some("postgres://x".into()),
            "APP_SECRET_KEY" => Some("0123456789abcdef0123456789abcdef".into()),
            _ => None,
        })
        .unwrap()
    }

    #[test]
    fn origin_check() {
        let config = cfg();
        let mut h = HeaderMap::new();
        assert!(origin_allowed(&h, &config), "sans Origin : client non navigateur");
        h.insert(header::HOST, HeaderValue::from_static("192.168.1.10:8080"));
        h.insert(header::ORIGIN, HeaderValue::from_static("http://192.168.1.10:8080"));
        assert!(origin_allowed(&h, &config));
        h.insert(header::ORIGIN, HeaderValue::from_static("http://evil.example"));
        assert!(!origin_allowed(&h, &config));
    }

    #[test]
    fn secure_cookie_behind_https_proxy() {
        let config = cfg();
        let mut h = HeaderMap::new();
        assert!(!cookie_secure(&h, &config));
        h.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        assert!(!cookie_secure(&h, &config));
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(cookie_secure(&h, &config));
        let untrusted = AppConfig {
            trust_proxy_headers: false,
            ..cfg()
        };
        assert!(!cookie_secure(&h, &untrusted));
        let forced = AppConfig {
            cookie_secure: true,
            ..cfg()
        };
        assert!(cookie_secure(&HeaderMap::new(), &forced));
    }

    #[test]
    fn client_ip_from_proxy_headers() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("192.168.1.50, 10.0.0.1"));
        assert_eq!(client_ip(&h, true, None), "192.168.1.50");
        assert_eq!(client_ip(&h, false, None), "inconnue");
    }
}
