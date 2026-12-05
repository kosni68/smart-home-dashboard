//! Suivi de position des téléphones (application Android du dossier
//! `android/`).
//!
//! Chaque téléphone suivi reçoit un jeton aléatoire de 256 bits, transmis une
//! seule fois par un lien de configuration (et son QR code) ; seul son
//! condensat SHA-256 est conservé. L'application envoie ses relevés par lots
//! avec ce jeton (`POST /api/location/report`, `Authorization: Bearer …`) et
//! les garde tant qu'un envoi n'a pas abouti : un relevé déjà reçu (même
//! téléphone, même instant) est ignoré, un relevé inexploitable est écarté
//! sans bloquer le reste du lot, qui serait sinon renvoyé indéfiniment.
//!
//! Les positions sont des données personnelles : lecture réservée aux comptes
//! connectés (jamais à l'invité du mode kiosque), conservation bornée par
//! `retention.location_points_days`.

use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use chrono::{DateTime, Duration, Utc};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::{
    crypto::{random_token, sha256_hex},
    error::{AppError, AppResult, Validator},
    state::AppState,
    totp::qr_svg,
};

/// Nombre maximal de téléphones suivis.
pub const MAX_TRACKERS: i64 = 20;
/// Nombre maximal de relevés par envoi (l'application en envoie 200 au plus).
pub const MAX_BATCH: usize = 250;
/// Nombre maximal de relevés renvoyés pour un trajet (les plus récents).
pub const MAX_TRACK_POINTS: i64 = 10_000;
/// Durée maximale d'un trajet demandé.
pub const MAX_TRACK_DAYS: i64 = 31;
/// Avance tolérée de l'horloge du téléphone.
pub const MAX_CLOCK_SKEW_MINUTES: i64 = 10;
/// Schéma des liens de configuration ouverts par l'application.
pub const SETUP_SCHEME: &str = "shd-localisation";
const MAX_NAME_CHARS: usize = 80;
const MAX_VERSION_CHARS: usize = 40;
const MAX_SERVER_URL_CHARS: usize = 200;

/// Relevé GPS d'un téléphone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, FromRow)]
pub struct Point {
    /// Instant du relevé (horloge du téléphone).
    pub recorded_at: DateTime<Utc>,
    pub latitude: f64,
    pub longitude: f64,
    /// Mètres au-dessus de l'ellipsoïde WGS 84.
    #[serde(default)]
    pub altitude: Option<f64>,
    /// Mètres par seconde.
    #[serde(default)]
    pub speed: Option<f64>,
    /// Cap en degrés (0 = nord).
    #[serde(default)]
    pub bearing: Option<f64>,
    /// Rayon d'incertitude horizontale, en mètres.
    #[serde(default)]
    pub accuracy: Option<f64>,
    /// Charge de la batterie, en pourcentage.
    #[serde(default)]
    pub battery: Option<i16>,
}

/// Téléphone suivi et sa dernière position connue.
#[derive(Debug, Clone, Serialize)]
pub struct Tracker {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    /// Dernier envoi accepté (même sans nouveau relevé).
    pub last_seen_at: Option<DateTime<Utc>>,
    pub app_version: Option<String>,
    pub last_point: Option<Point>,
}

/// Configuration d'un téléphone : à transmettre à l'application, une seule fois.
#[derive(Debug, Clone, Serialize)]
pub struct Setup {
    pub token: String,
    /// Adresse du tableau de bord enregistrée dans le lien.
    pub server_url: String,
    /// Lien `shd-localisation://setup?…` ouvert par l'application.
    pub link: String,
    /// QR code du lien, à scanner depuis l'application.
    pub qr_svg: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrackerCreated {
    pub tracker: Tracker,
    pub setup: Setup,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewTracker {
    pub name: String,
    /// Adresse du tableau de bord vue par le navigateur (`location.origin`).
    pub server_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrackerUpdate {
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TokenRequest {
    pub server_url: String,
}

/// Lot de relevés envoyé par l'application. Les relevés sont lus un à un :
/// un relevé mal formé est compté comme écarté, sans faire échouer le lot.
#[derive(Debug, Clone, Deserialize)]
pub struct Report {
    pub points: Vec<Value>,
    #[serde(default)]
    pub app_version: Option<String>,
}

/// Réponse à un envoi : l'application oublie le lot dès qu'elle la reçoit.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReportOutcome {
    /// Relevés enregistrés.
    pub accepted: u64,
    /// Relevés déjà reçus (renvoi après une réponse perdue).
    pub duplicates: u64,
    /// Relevés inexploitables (position, instant ou format).
    pub rejected: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrackQuery {
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
}

/// Trajet d'un téléphone sur une période, du plus ancien relevé au plus récent.
#[derive(Debug, Clone, Serialize)]
pub struct Track {
    pub tracker_id: Uuid,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub points: Vec<Point>,
    /// Période trop chargée : seuls les relevés les plus récents sont renvoyés.
    pub truncated: bool,
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Relevé retenu, sans ses champs facultatifs hors limites ; `None` si la
/// position ou l'instant sont inexploitables. `oldest` : début de la durée de
/// conservation (un relevé plus ancien serait aussitôt purgé).
pub fn sanitize(mut p: Point, now: DateTime<Utc>, oldest: DateTime<Utc>) -> Option<Point> {
    let position_ok = (-90.0..=90.0).contains(&p.latitude)
        && (-180.0..=180.0).contains(&p.longitude)
        // 0° N 0° E : position par défaut d'un récepteur sans relevé.
        && (p.latitude.abs() > f64::EPSILON || p.longitude.abs() > f64::EPSILON);
    let time_ok = p.recorded_at <= now + Duration::minutes(MAX_CLOCK_SKEW_MINUTES) && p.recorded_at >= oldest;
    if !position_ok || !time_ok {
        return None;
    }
    let within = |v: Option<f64>, min: f64, max: f64| v.filter(|x| (min..=max).contains(x));
    p.altitude = within(p.altitude, -1_000.0, 20_000.0);
    p.speed = within(p.speed, 0.0, 400.0);
    p.bearing = within(p.bearing, 0.0, 360.0);
    p.accuracy = within(p.accuracy, 0.0, 100_000.0);
    p.battery = p.battery.filter(|b| (0..=100).contains(b));
    Some(p)
}

/// Adresse du tableau de bord réduite à son origine (`https://hôte:port`).
pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.chars().count() > MAX_SERVER_URL_CHARS {
        return Err(format!("{MAX_SERVER_URL_CHARS} caractères maximum"));
    }
    let url = url::Url::parse(raw).map_err(|_| "adresse invalide".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("adresse en http:// ou https:// attendue".into());
    }
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err("adresse sans identifiants attendue".into());
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err("adresse du tableau de bord sans chemin attendue".into());
    }
    Ok(url.origin().ascii_serialization())
}

/// Lien de configuration ouvert par l'application Android.
pub fn setup_link(server_url: &str, token: &str, name: &str) -> String {
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    format!(
        "{SETUP_SCHEME}://setup?server={}&token={token}&name={}",
        enc(server_url),
        enc(name)
    )
}

/// Nouveau jeton et configuration à transmettre au téléphone ; renvoie aussi
/// le condensat à enregistrer.
fn new_setup(server_url: &str, name: &str) -> AppResult<(Setup, String)> {
    let token = random_token();
    let hash = sha256_hex(&token);
    let link = setup_link(server_url, &token, name);
    let qr_svg = qr_svg(&link).map_err(|e| AppError::Internal(anyhow::anyhow!("QR code : {e}")))?;
    Ok((
        Setup {
            token,
            server_url: server_url.to_string(),
            link,
            qr_svg,
        },
        hash,
    ))
}

fn validate_server_url(v: &mut Validator, raw: &str) -> Option<String> {
    match normalize_server_url(raw) {
        Ok(url) => Some(url),
        Err(message) => {
            v.add("server_url", message);
            None
        }
    }
}

/// Jeton au format de [`random_token`] : 64 chiffres hexadécimaux.
fn token_format_ok(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------
// Téléphones
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct TrackerRow {
    id: Uuid,
    name: String,
    enabled: bool,
    created_at: DateTime<Utc>,
    last_seen_at: Option<DateTime<Utc>>,
    app_version: Option<String>,
    recorded_at: Option<DateTime<Utc>>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    altitude: Option<f64>,
    speed: Option<f64>,
    bearing: Option<f64>,
    accuracy: Option<f64>,
    battery: Option<i16>,
}

impl From<TrackerRow> for Tracker {
    fn from(r: TrackerRow) -> Self {
        let last_point = match (r.recorded_at, r.latitude, r.longitude) {
            (Some(recorded_at), Some(latitude), Some(longitude)) => Some(Point {
                recorded_at,
                latitude,
                longitude,
                altitude: r.altitude,
                speed: r.speed,
                bearing: r.bearing,
                accuracy: r.accuracy,
                battery: r.battery,
            }),
            _ => None,
        };
        Self {
            id: r.id,
            name: r.name,
            enabled: r.enabled,
            created_at: r.created_at,
            last_seen_at: r.last_seen_at,
            app_version: r.app_version,
            last_point,
        }
    }
}

const TRACKER_SELECT: &str = "SELECT t.id, t.name, t.enabled, t.created_at, t.last_seen_at, t.app_version,
        p.recorded_at, p.latitude, p.longitude, p.altitude, p.speed, p.bearing, p.accuracy, p.battery
    FROM location_trackers t
    LEFT JOIN LATERAL (
        SELECT recorded_at, latitude, longitude, altitude, speed, bearing, accuracy, battery
        FROM location_points WHERE tracker_id = t.id
        ORDER BY recorded_at DESC LIMIT 1
    ) p ON true";

const POINT_COLUMNS: &str = "recorded_at, latitude, longitude, altitude, speed, bearing, accuracy, battery";

/// Téléphones suivis, par nom, avec leur dernière position.
pub async fn list(db: &PgPool) -> Result<Vec<Tracker>, sqlx::Error> {
    let rows: Vec<TrackerRow> = sqlx::query_as(&format!("{TRACKER_SELECT} ORDER BY lower(t.name), t.created_at"))
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(Tracker::from).collect())
}

pub async fn get(db: &PgPool, id: Uuid) -> AppResult<Tracker> {
    let row: Option<TrackerRow> = sqlx::query_as(&format!("{TRACKER_SELECT} WHERE t.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?;
    row.map(Tracker::from).ok_or_else(|| AppError::not_found("téléphone"))
}

pub async fn create(db: &PgPool, input: NewTracker) -> AppResult<TrackerCreated> {
    let mut v = Validator::new();
    v.name("name", &input.name, MAX_NAME_CHARS);
    let server_url = validate_server_url(&mut v, &input.server_url);
    v.finish()?;
    let server_url = server_url.expect("adresse validée");
    let name = input.name.trim();

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM location_trackers")
        .fetch_one(db)
        .await?;
    if count >= MAX_TRACKERS {
        return Err(AppError::Conflict(format!(
            "{MAX_TRACKERS} téléphones suivis au maximum : supprimez ceux qui ne servent plus"
        )));
    }
    let (setup, hash) = new_setup(&server_url, name)?;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO location_trackers (id, name, token_hash) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(name)
        .bind(&hash)
        .execute(db)
        .await?;
    Ok(TrackerCreated {
        tracker: get(db, id).await?,
        setup,
    })
}

pub async fn update(db: &PgPool, id: Uuid, input: TrackerUpdate) -> AppResult<Tracker> {
    let mut v = Validator::new();
    v.name("name", &input.name, MAX_NAME_CHARS);
    v.finish()?;
    let updated = sqlx::query("UPDATE location_trackers SET name = $2, enabled = $3 WHERE id = $1")
        .bind(id)
        .bind(input.name.trim())
        .bind(input.enabled)
        .execute(db)
        .await?
        .rows_affected();
    if updated == 0 {
        return Err(AppError::not_found("téléphone"));
    }
    get(db, id).await
}

/// Remplace le jeton du téléphone : l'ancien est aussitôt refusé.
pub async fn renew_token(db: &PgPool, id: Uuid, input: TokenRequest) -> AppResult<(Tracker, Setup)> {
    let mut v = Validator::new();
    let server_url = validate_server_url(&mut v, &input.server_url);
    v.finish()?;
    let tracker = get(db, id).await?;
    let (setup, hash) = new_setup(&server_url.expect("adresse validée"), &tracker.name)?;
    sqlx::query("UPDATE location_trackers SET token_hash = $2 WHERE id = $1")
        .bind(id)
        .bind(&hash)
        .execute(db)
        .await?;
    Ok((tracker, setup))
}

/// Supprime le téléphone et tout son historique de positions.
pub async fn delete(db: &PgPool, id: Uuid) -> AppResult<String> {
    let name: Option<String> = sqlx::query_scalar("DELETE FROM location_trackers WHERE id = $1 RETURNING name")
        .bind(id)
        .fetch_optional(db)
        .await?;
    name.ok_or_else(|| AppError::not_found("téléphone"))
}

/// Trajet du téléphone : par défaut les dernières 24 heures.
pub async fn track(db: &PgPool, id: Uuid, q: TrackQuery, now: DateTime<Utc>) -> AppResult<Track> {
    let to = q.to.unwrap_or(now);
    let from = q.from.unwrap_or(to - Duration::hours(24));
    let mut v = Validator::new();
    v.check(from < to, "from", "doit précéder la fin de la période");
    v.check(
        to - from <= Duration::days(MAX_TRACK_DAYS),
        "from",
        format!("période de {MAX_TRACK_DAYS} jours maximum"),
    );
    v.finish()?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM location_trackers WHERE id = $1)")
        .bind(id)
        .fetch_one(db)
        .await?;
    if !exists {
        return Err(AppError::not_found("téléphone"));
    }
    let mut points: Vec<Point> = sqlx::query_as(&format!(
        "SELECT {POINT_COLUMNS} FROM location_points
         WHERE tracker_id = $1 AND recorded_at >= $2 AND recorded_at <= $3
         ORDER BY recorded_at DESC LIMIT $4"
    ))
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(MAX_TRACK_POINTS + 1)
    .fetch_all(db)
    .await?;
    let truncated = points.len() as i64 > MAX_TRACK_POINTS;
    points.truncate(MAX_TRACK_POINTS as usize);
    points.reverse();
    Ok(Track {
        tracker_id: id,
        from,
        to,
        points,
        truncated,
    })
}

// ---------------------------------------------------------------------------
// Envois des téléphones
// ---------------------------------------------------------------------------

/// Téléphone authentifié par son jeton (`Authorization: Bearer …`).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct TrackerAuth {
    pub id: Uuid,
    pub name: String,
}

impl FromRequestParts<AppState> for TrackerAuth {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| token_format_ok(t))
            .ok_or(AppError::Unauthorized)?;
        let row: Option<(Uuid, String, bool)> =
            sqlx::query_as("SELECT id, name, enabled FROM location_trackers WHERE token_hash = $1")
                .bind(sha256_hex(token))
                .fetch_optional(&state.db)
                .await?;
        match row {
            None => Err(AppError::Unauthorized),
            Some((_, name, false)) => Err(AppError::Forbidden(format!(
                "suivi de « {name} » désactivé dans le tableau de bord"
            ))),
            Some((id, name, true)) => Ok(Self { id, name }),
        }
    }
}

/// Enregistre un lot de relevés ; renvoie aussi le relevé le plus récent du
/// téléphone quand le lot en a apporté de nouveaux (diffusion temps réel).
pub async fn record(
    db: &PgPool,
    tracker: &TrackerAuth,
    report: Report,
    retention_days: u32,
    now: DateTime<Utc>,
) -> AppResult<(ReportOutcome, Option<Point>)> {
    if report.points.len() > MAX_BATCH {
        return Err(AppError::BadRequest(format!("{MAX_BATCH} relevés maximum par envoi")));
    }
    let oldest = now - Duration::days(i64::from(retention_days));
    let total = report.points.len() as u64;
    let points: Vec<Point> = report
        .points
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Point>(v).ok())
        .filter_map(|p| sanitize(p, now, oldest))
        .collect();
    let valid = points.len() as u64;

    let accepted = if points.is_empty() {
        0
    } else {
        let mut times = Vec::with_capacity(points.len());
        let mut lats = Vec::with_capacity(points.len());
        let mut lons = Vec::with_capacity(points.len());
        let mut alts = Vec::with_capacity(points.len());
        let mut speeds = Vec::with_capacity(points.len());
        let mut bearings = Vec::with_capacity(points.len());
        let mut accuracies = Vec::with_capacity(points.len());
        let mut batteries = Vec::with_capacity(points.len());
        for p in &points {
            times.push(p.recorded_at);
            lats.push(p.latitude);
            lons.push(p.longitude);
            alts.push(p.altitude);
            speeds.push(p.speed);
            bearings.push(p.bearing);
            accuracies.push(p.accuracy);
            batteries.push(p.battery);
        }
        sqlx::query(
            "INSERT INTO location_points
                 (tracker_id, recorded_at, latitude, longitude, altitude, speed, bearing, accuracy, battery)
             SELECT $1, u.* FROM UNNEST($2::timestamptz[], $3::float8[], $4::float8[], $5::float8[],
                                        $6::float8[], $7::float8[], $8::float8[], $9::int2[]) AS u
             ON CONFLICT (tracker_id, recorded_at) DO NOTHING",
        )
        .bind(tracker.id)
        .bind(&times)
        .bind(&lats)
        .bind(&lons)
        .bind(&alts)
        .bind(&speeds)
        .bind(&bearings)
        .bind(&accuracies)
        .bind(&batteries)
        .execute(db)
        .await?
        .rows_affected()
    };

    let version = report
        .app_version
        .map(|v| v.trim().chars().take(MAX_VERSION_CHARS).collect::<String>())
        .filter(|v| !v.is_empty());
    sqlx::query(
        "UPDATE location_trackers SET last_seen_at = now(), app_version = COALESCE($2, app_version) WHERE id = $1",
    )
    .bind(tracker.id)
    .bind(version)
    .execute(db)
    .await?;

    let latest = if accepted > 0 {
        sqlx::query_as(&format!(
            "SELECT {POINT_COLUMNS} FROM location_points WHERE tracker_id = $1 ORDER BY recorded_at DESC LIMIT 1"
        ))
        .bind(tracker.id)
        .fetch_optional(db)
        .await?
    } else {
        None
    };
    Ok((
        ReportOutcome {
            accepted,
            duplicates: valid - accepted,
            rejected: total - valid,
        },
        latest,
    ))
}

/// Supprime les relevés plus anciens que la durée de conservation.
pub async fn purge(db: &PgPool, retention_days: u32) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM location_points WHERE recorded_at < now() - make_interval(days => $1)")
            .bind(i32::try_from(retention_days).unwrap_or(i32::MAX))
            .execute(db)
            .await?
            .rows_affected(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn point(lat: f64, lon: f64, when: &str) -> Point {
        Point {
            recorded_at: at(when),
            latitude: lat,
            longitude: lon,
            altitude: Some(312.0),
            speed: Some(1.4),
            bearing: Some(90.0),
            accuracy: Some(8.0),
            battery: Some(76),
        }
    }

    const NOW: &str = "2026-12-05T12:00:00Z";
    const OLDEST: &str = "2026-09-06T12:00:00Z";

    fn keep(p: Point) -> Option<Point> {
        sanitize(p, at(NOW), at(OLDEST))
    }

    #[test]
    fn valid_points_are_kept_unchanged() {
        let p = point(47.75, 7.34, "2026-12-05T11:59:00Z");
        assert_eq!(keep(p.clone()), Some(p));
    }

    #[test]
    fn unusable_positions_are_rejected() {
        assert!(keep(point(91.0, 7.0, "2026-12-05T11:00:00Z")).is_none());
        assert!(keep(point(47.0, -180.5, "2026-12-05T11:00:00Z")).is_none());
        assert!(keep(point(0.0, 0.0, "2026-12-05T11:00:00Z")).is_none(), "0° N 0° E");
        assert!(keep(point(0.0, 7.0, "2026-12-05T11:00:00Z")).is_some(), "équateur");
    }

    #[test]
    fn instants_outside_the_window_are_rejected() {
        assert!(
            keep(point(47.0, 7.0, "2026-12-05T12:09:00Z")).is_some(),
            "horloge en avance tolérée"
        );
        assert!(
            keep(point(47.0, 7.0, "2026-12-05T12:11:00Z")).is_none(),
            "trop dans le futur"
        );
        assert!(
            keep(point(47.0, 7.0, "2026-09-06T11:59:59Z")).is_none(),
            "hors conservation"
        );
    }

    #[test]
    fn out_of_range_optional_fields_are_dropped() {
        let mut p = point(47.0, 7.0, "2026-12-05T11:00:00Z");
        p.altitude = Some(50_000.0);
        p.speed = Some(-1.0);
        p.bearing = Some(361.0);
        p.accuracy = Some(-3.0);
        p.battery = Some(140);
        let kept = keep(p).unwrap();
        assert_eq!(
            (kept.altitude, kept.speed, kept.bearing, kept.accuracy, kept.battery),
            (None, None, None, None, None)
        );
    }

    #[test]
    fn server_url_is_reduced_to_its_origin() {
        assert_eq!(
            normalize_server_url("http://192.168.1.20:8080/").unwrap(),
            "http://192.168.1.20:8080"
        );
        assert_eq!(
            normalize_server_url(" https://maison.local ").unwrap(),
            "https://maison.local"
        );
        assert!(normalize_server_url("ftp://maison.local").is_err());
        assert!(normalize_server_url("https://admin:secret@maison.local").is_err());
        assert!(normalize_server_url("https://maison.local/location?x=1").is_err());
        assert!(normalize_server_url("maison.local").is_err());
    }

    #[test]
    fn setup_link_encodes_its_parameters() {
        let link = setup_link("http://192.168.1.20:8080", &"ab".repeat(32), "Téléphone de Léa");
        assert_eq!(
            link,
            format!(
                "shd-localisation://setup?server=http%3A%2F%2F192%2E168%2E1%2E20%3A8080&token={}&name=T%C3%A9l%C3%A9phone%20de%20L%C3%A9a",
                "ab".repeat(32)
            )
        );
    }

    #[test]
    fn token_format_matches_random_tokens() {
        assert!(token_format_ok(&random_token()));
        assert!(!token_format_ok("court"));
        assert!(!token_format_ok(&"z".repeat(64)));
    }
}
