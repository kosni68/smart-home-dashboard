//! Double authentification par code à usage unique (TOTP, RFC 6238 :
//! HMAC-SHA1, 6 chiffres, pas de 30 secondes), compatible avec les
//! applications d'authentification courantes (Aegis, Google Authenticator,
//! 2FAS, Bitwarden...).
//!
//! - Activation en deux temps : secret provisoire présenté en QR code, puis
//!   confirmation par un premier code ; dix codes de secours à usage unique
//!   sont alors remis une seule fois (seul leur condensat est conservé).
//! - Connexion : après le mot de passe, un défi de 5 minutes attend le code
//!   (ou un code de secours). Un code déjà accepté ne peut pas être rejoué ;
//!   les échecs comptent dans la limitation des tentatives de connexion.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use sha1::Sha1;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    crypto::{self, random_bytes, random_token, sha256_hex},
    error::{AppError, AppResult},
    state::AppState,
};

pub const STEP_SECONDS: i64 = 30;
const DIGITS: u32 = 6;
const SECRET_BYTES: usize = 20;
pub const RECOVERY_CODES: usize = 10;
const ISSUER: &str = "Maison connectée";
const CHALLENGE_TTL: Duration = Duration::from_secs(300);
const CHALLENGE_ATTEMPTS: u32 = 5;
/// Codes de secours : lettres et chiffres sans caractères ambigus (0/o, 1/l/i).
const RECOVERY_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn secret_key(user_id: Uuid) -> String {
    format!("totp:{user_id}")
}

fn pending_key(user_id: Uuid) -> String {
    format!("totp-pending:{user_id}")
}

/// Base32 (RFC 4648) sans remplissage, format attendu par les applications.
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Décodage tolérant (casse, espaces, remplissage).
pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let v = BASE32.iter().position(|&a| a as char == c.to_ascii_uppercase())? as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// Code HOTP (RFC 4226) d'un compteur.
pub fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC accepte toute taille de clé");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let offset = usize::from(h[19] & 0x0f);
    let bin = u32::from_be_bytes([h[offset] & 0x7f, h[offset + 1], h[offset + 2], h[offset + 3]]);
    bin % 10u32.pow(DIGITS)
}

pub fn step_at(t: DateTime<Utc>) -> i64 {
    t.timestamp().div_euclid(STEP_SECONDS)
}

/// Pas de temps du code s'il est juste (tolérance d'un pas de part et d'autre
/// pour les horloges légèrement décalées).
pub fn verify_code(secret: &[u8], code: &str, now_step: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != DIGITS as usize || !code.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let value: u32 = code.parse().ok()?;
    (now_step - 1..=now_step + 1).find(|s| *s >= 0 && hotp(secret, *s as u64) == value)
}

pub fn otpauth_uri(secret_b32: &str, username: &str) -> String {
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    format!(
        "otpauth://totp/{}:{}?secret={secret_b32}&issuer={}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
        enc(ISSUER),
        enc(username),
        enc(ISSUER)
    )
}

pub fn qr_svg(data: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(data.as_bytes()).map_err(|e| e.to_string())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build())
}

/// Code de secours aléatoire, ex. « k7m2p-x9qta ».
pub fn generate_recovery_code() -> String {
    let mut chars = Vec::with_capacity(10);
    while chars.len() < 10 {
        // Tirage par rejet : distribution uniforme sur l'alphabet.
        for b in random_bytes::<16>() {
            let limit = (256 / RECOVERY_ALPHABET.len() * RECOVERY_ALPHABET.len()) as u8;
            if b < limit && chars.len() < 10 {
                chars.push(RECOVERY_ALPHABET[usize::from(b) % RECOVERY_ALPHABET.len()] as char);
            }
        }
    }
    let s: String = chars.into_iter().collect();
    format!("{}-{}", &s[..5], &s[5..])
}

pub fn normalize_recovery_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct TotpStatus {
    pub enabled: bool,
    pub recovery_codes_left: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TotpSetup {
    /// Secret en base32 (saisie manuelle dans l'application).
    pub secret: String,
    pub otpauth_uri: String,
    pub qr_svg: String,
}

pub async fn status(db: &PgPool, user_id: Uuid) -> Result<TotpStatus, sqlx::Error> {
    let (enabled, left): (bool, i64) = sqlx::query_as(
        "SELECT u.totp_enabled, (SELECT count(*) FROM recovery_codes r WHERE r.user_id = u.id AND r.used_at IS NULL)
         FROM users u WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_one(db)
    .await?;
    Ok(TotpStatus {
        enabled,
        recovery_codes_left: left,
    })
}

/// Première étape : secret provisoire, remplacé à chaque nouvelle demande.
pub async fn begin_setup(app: &AppState, user: &AuthUser) -> AppResult<TotpSetup> {
    if status(&app.db, user.id).await?.enabled {
        return Err(AppError::Conflict(
            "la double authentification est déjà active : désactivez-la d'abord".into(),
        ));
    }
    let secret = base32_encode(&random_bytes::<SECRET_BYTES>());
    crypto::put_secret(&app.db, &app.crypto, &pending_key(user.id), &secret).await?;
    let uri = otpauth_uri(&secret, &user.username);
    Ok(TotpSetup {
        qr_svg: qr_svg(&uri).map_err(anyhow::Error::msg)?,
        otpauth_uri: uri,
        secret,
    })
}

async fn replace_recovery_codes(db: &PgPool, user_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
    let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| generate_recovery_code()).collect();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    for code in &codes {
        sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES ($1, $2)")
            .bind(user_id)
            .bind(sha256_hex(&normalize_recovery_code(code)))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(codes)
}

/// Seconde étape : le premier code confirme l'enrôlement ; renvoie les codes de secours.
pub async fn enable(app: &AppState, user_id: Uuid, code: &str) -> AppResult<Vec<String>> {
    let pending = crypto::get_secret(&app.db, &app.crypto, &pending_key(user_id))
        .await?
        .ok_or_else(|| AppError::Conflict("aucune activation en cours : recommencez".into()))?;
    let secret = base32_decode(&pending).ok_or_else(|| anyhow::anyhow!("secret TOTP illisible"))?;
    let step = verify_code(&secret, code, step_at(Utc::now()))
        .ok_or_else(|| AppError::field("code", "code incorrect (vérifiez l'heure du téléphone)"))?;
    crypto::put_secret(&app.db, &app.crypto, &secret_key(user_id), &pending).await?;
    crypto::delete_secret(&app.db, &pending_key(user_id)).await?;
    sqlx::query("UPDATE users SET totp_enabled = true, totp_last_step = $2, updated_at = now() WHERE id = $1")
        .bind(user_id)
        .bind(step)
        .execute(&app.db)
        .await?;
    Ok(replace_recovery_codes(&app.db, user_id).await?)
}

/// Nouveaux codes de secours (les précédents sont invalidés).
pub async fn regenerate_recovery_codes(app: &AppState, user_id: Uuid, code: &str) -> AppResult<Vec<String>> {
    match verify_second_factor(app, user_id, code).await? {
        Some(SecondFactor::Totp) => Ok(replace_recovery_codes(&app.db, user_id).await?),
        _ => Err(AppError::field(
            "code",
            "code de l'application incorrect ou déjà utilisé",
        )),
    }
}

pub async fn disable(db: &PgPool, user_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE users SET totp_enabled = false, totp_last_step = NULL, updated_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM secrets WHERE key = $1 OR key = $2")
        .bind(secret_key(user_id))
        .bind(pending_key(user_id))
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondFactor {
    Totp,
    /// Code de secours consommé ; codes restants.
    Recovery {
        left: i64,
    },
}

/// Vérifie un code de l'application (6 chiffres, non rejoué) ou un code de secours.
pub async fn verify_second_factor(app: &AppState, user_id: Uuid, code: &str) -> AppResult<Option<SecondFactor>> {
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() == DIGITS as usize && digits.chars().all(|c| c.is_ascii_digit()) {
        let Some(stored) = crypto::get_secret(&app.db, &app.crypto, &secret_key(user_id)).await? else {
            return Ok(None);
        };
        let secret = base32_decode(&stored).ok_or_else(|| anyhow::anyhow!("secret TOTP illisible"))?;
        let Some(step) = verify_code(&secret, &digits, step_at(Utc::now())) else {
            return Ok(None);
        };
        // Un code accepté ne l'est qu'une fois (ni lui, ni un code plus ancien).
        let accepted = sqlx::query(
            "UPDATE users SET totp_last_step = $2 WHERE id = $1 AND totp_enabled AND (totp_last_step IS NULL OR totp_last_step < $2)",
        )
        .bind(user_id)
        .bind(step)
        .execute(&app.db)
        .await?
        .rows_affected()
            == 1;
        return Ok(accepted.then_some(SecondFactor::Totp));
    }
    let used = sqlx::query(
        "UPDATE recovery_codes SET used_at = now() WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
    )
    .bind(user_id)
    .bind(sha256_hex(&normalize_recovery_code(code)))
    .execute(&app.db)
    .await?
    .rows_affected()
        == 1;
    if !used {
        return Ok(None);
    }
    let left = status(&app.db, user_id).await?.recovery_codes_left;
    Ok(Some(SecondFactor::Recovery { left }))
}

struct Challenge {
    user: AuthUser,
    limiter_key: String,
    expires: Instant,
    attempts: u32,
}

/// Défis de connexion en attente du second facteur (mémoire uniquement).
#[derive(Default)]
pub struct Challenges {
    inner: Mutex<HashMap<String, Challenge>>,
}

impl Challenges {
    pub fn issue(&self, user: AuthUser, limiter_key: String) -> String {
        let token = random_token();
        let mut map = self.inner.lock().expect("verrou défis");
        map.retain(|_, c| c.expires > Instant::now());
        map.insert(
            sha256_hex(&token),
            Challenge {
                user,
                limiter_key,
                expires: Instant::now() + CHALLENGE_TTL,
                attempts: 0,
            },
        );
        token
    }

    /// Utilisateur et clé de limitation d'un défi encore valable.
    pub fn get(&self, token: &str) -> Option<(AuthUser, String)> {
        let map = self.inner.lock().expect("verrou défis");
        map.get(&sha256_hex(token))
            .filter(|c| c.expires > Instant::now())
            .map(|c| (c.user.clone(), c.limiter_key.clone()))
    }

    /// Échec : le défi est abandonné après trop d'essais.
    pub fn fail(&self, token: &str) {
        let mut map = self.inner.lock().expect("verrou défis");
        let key = sha256_hex(token);
        if let Some(c) = map.get_mut(&key) {
            c.attempts += 1;
            if c.attempts >= CHALLENGE_ATTEMPTS {
                map.remove(&key);
            }
        }
    }

    pub fn remove(&self, token: &str) {
        self.inner.lock().expect("verrou défis").remove(&sha256_hex(token));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_reference_codes() {
        // Annexe B de la RFC 6238 (SHA-1, 8 chiffres) : 6 derniers chiffres.
        let secret = b"12345678901234567890";
        for (t, expected) in [
            (59, 287_082),
            (1_111_111_109, 81_804),
            (1_234_567_890, 5_924),
            (2_000_000_000, 279_037),
        ] {
            assert_eq!(hotp(secret, (t / 30) as u64), expected, "t = {t}");
        }
    }

    #[test]
    fn base32_roundtrip() {
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("mzxw 6ytb oi======").unwrap(), b"foobar");
        let secret = random_bytes::<20>();
        assert_eq!(base32_decode(&base32_encode(&secret)).unwrap(), secret);
        assert!(base32_decode("1189").is_none());
    }

    #[test]
    fn codes_are_accepted_one_step_around_now() {
        let secret = b"12345678901234567890";
        let now = 1_234_567_890 / 30;
        let code = |s: i64| format!("{:06}", hotp(secret, s as u64));
        assert_eq!(verify_code(secret, &code(now), now), Some(now));
        assert_eq!(verify_code(secret, &code(now - 1), now), Some(now - 1));
        assert_eq!(verify_code(secret, &code(now + 1), now), Some(now + 1));
        assert_eq!(verify_code(secret, &code(now - 3), now), None);
        assert_eq!(verify_code(secret, "12345", now), None);
        assert_eq!(verify_code(secret, "abcdef", now), None);
        let spaced = format!("{} {}", &code(now)[..3], &code(now)[3..]);
        assert_eq!(verify_code(secret, &spaced, now), Some(now));
    }

    #[test]
    fn enrollment_uri_and_qr_code() {
        let uri = otpauth_uri("JBSWY3DPEHPK3PXP", "nico");
        assert!(uri.starts_with(
            "otpauth://totp/Maison%20connect%C3%A9e:nico?secret=JBSWY3DPEHPK3PXP&issuer=Maison%20connect%C3%A9e"
        ));
        let svg = qr_svg(&uri).unwrap();
        assert!(svg.contains("<svg") && svg.contains("#000000"));
    }

    #[test]
    fn recovery_codes_are_readable_and_normalized() {
        let code = generate_recovery_code();
        assert_eq!(code.len(), 11);
        assert_eq!(&code[5..6], "-");
        assert!(code.chars().all(|c| c == '-' || RECOVERY_ALPHABET.contains(&(c as u8))));
        assert_ne!(code, generate_recovery_code());
        assert_eq!(normalize_recovery_code(" K7M2P-X9QTA "), "k7m2px9qta");
    }

    #[test]
    fn challenges_expire_after_too_many_attempts() {
        let c = Challenges::default();
        let token = c.issue(AuthUser::anonymous(), "ip|user".into());
        assert!(c.get(&token).is_some());
        assert!(c.get("autre").is_none());
        for _ in 0..CHALLENGE_ATTEMPTS {
            c.fail(&token);
        }
        assert!(c.get(&token).is_none());
    }
}
