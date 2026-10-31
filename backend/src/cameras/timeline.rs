//! Chronologie des détections des caméras (mouvement, personne).
//!
//! Chaque début de détection est enregistré avec le mode de la maison ; une
//! photo instantanée réduite (vignette JPEG) y est jointe si l'option est
//! activée, au plus une toutes les [`SNAPSHOT_INTERVAL`] par caméra. Les
//! détections sont conservées aussi longtemps que les enregistrements vidéo,
//! sauf celles mises en favoris, gardées jusqu'à leur suppression avec la
//! copie de leur vidéo ([`super::saved`]).

use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use image::{DynamicImage, codecs::jpeg::JpegEncoder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::{
    detection,
    onvif::Detection,
    recording::{self, COVERS, RecordingRow},
    saved,
};
use crate::{
    error::{AppError, AppResult},
    state::AppState,
    storage::describe_db_error,
};

/// Intervalle minimal entre deux photos d'une même caméra.
pub const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(20);
/// Plus grande dimension d'une vignette (pixels).
pub const THUMBNAIL_SIZE: u32 = 480;
/// Détections renvoyées au plus pour une journée.
const MAX_PER_DAY: i64 = 2000;
/// Favoris renvoyés au plus (les plus récents).
const MAX_FAVORITES: i64 = 500;

const COLUMNS: &str =
    "id, camera_id, detection, started_at, ended_at, house_mode, snapshot IS NOT NULL AS has_snapshot, favorite";

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct DetectionRow {
    pub id: i64,
    pub camera_id: Uuid,
    pub detection: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub house_mode: Option<String>,
    pub has_snapshot: bool,
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Timeline {
    pub date: NaiveDate,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub detections: Vec<DetectionRow>,
    pub recordings: Vec<RecordingRow>,
}

/// Détections en favoris, tous jours confondus, et enregistrements qui les couvrent.
#[derive(Debug, Clone, Serialize)]
pub struct Favorites {
    pub detections: Vec<DetectionRow>,
    pub recordings: Vec<RecordingRow>,
}

fn detection_name(d: Detection) -> &'static str {
    match d {
        Detection::Motion => "motion",
        Detection::Person => "person",
    }
}

/// Réduit une photo JPEG en vignette (proportions conservées).
pub fn thumbnail(jpeg: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(jpeg).map_err(|e| format!("photo illisible : {e}"))?;
    let small = if img.width().max(img.height()) > THUMBNAIL_SIZE {
        img.thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
    } else {
        img
    };
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(small.to_rgb8())
        .write_with_encoder(JpegEncoder::new_with_quality(&mut out, 75))
        .map_err(|e| format!("encodage de la vignette impossible : {e}"))?;
    Ok(out)
}

/// La caméra peut-elle être photographiée maintenant ? (réserve le créneau)
fn reserve_snapshot(app: &AppState, camera_id: Uuid) -> bool {
    let mut last = app.cameras.last_snapshot.lock().expect("verrou photos");
    if last.get(&camera_id).is_some_and(|t| t.elapsed() < SNAPSHOT_INTERVAL) {
        return false;
    }
    last.insert(camera_id, Instant::now());
    true
}

/// Début d'une détection : enregistrement, puis vignette si activée.
pub async fn record_start(app: AppState, camera_id: Uuid, detection: Detection, at: DateTime<Utc>) {
    let mode = serde_json::to_value(app.house.mode())
        .ok()
        .and_then(|v| v.as_str().map(str::to_string));
    let id: i64 = match sqlx::query_scalar(
        "INSERT INTO camera_detections (camera_id, detection, started_at, house_mode) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(camera_id)
    .bind(detection_name(detection))
    .bind(at)
    .bind(&mode)
    .fetch_one(&app.db)
    .await
    {
        Ok(id) => id,
        Err(e) => {
            tracing::warn!(erreur = %describe_db_error(&e), "détection non enregistrée");
            return;
        }
    };
    let publish = |has_snapshot: bool| {
        app.hub.publish(
            "camera_detection",
            &json!({ "id": id, "camera_id": camera_id, "detection": detection_name(detection), "started_at": at, "has_snapshot": has_snapshot }),
        );
    };
    if !app.settings.get().cameras.detection_snapshots || !reserve_snapshot(&app, camera_id) {
        publish(false);
        return;
    }
    let photo = match detection::snapshot(&app, camera_id).await {
        Ok(jpeg) => tokio::task::spawn_blocking(move || thumbnail(&jpeg))
            .await
            .unwrap_or_else(|e| Err(e.to_string())),
        Err(e) => Err(e),
    };
    match photo {
        Ok(bytes) => {
            if let Err(e) = sqlx::query("UPDATE camera_detections SET snapshot = $2 WHERE id = $1")
                .bind(id)
                .bind(bytes)
                .execute(&app.db)
                .await
            {
                tracing::warn!(erreur = %describe_db_error(&e), "vignette non enregistrée");
            }
            publish(true);
        }
        Err(e) => {
            tracing::debug!(camera = %camera_id, erreur = %e, "vignette de détection indisponible");
            publish(false);
        }
    }
}

/// Fin d'une détection (toutes celles de la caméra si `detection` est absent).
pub async fn record_end(db: PgPool, camera_id: Uuid, detection: Option<Detection>, at: DateTime<Utc>) {
    if let Err(e) = sqlx::query(
        "UPDATE camera_detections SET ended_at = GREATEST(started_at, $3)
         WHERE camera_id = $1 AND ended_at IS NULL AND ($2::text IS NULL OR detection = $2)",
    )
    .bind(camera_id)
    .bind(detection.map(detection_name))
    .bind(at)
    .execute(&db)
    .await
    {
        tracing::warn!(erreur = %describe_db_error(&e), "fin de détection non enregistrée");
    }
}

/// Bornes UTC d'une journée locale.
pub fn day_bounds(tz: chrono_tz::Tz, date: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let at = |d: NaiveDate| {
        tz.from_local_datetime(&d.and_time(NaiveTime::MIN))
            .earliest()
            .map_or_else(|| d.and_time(NaiveTime::MIN).and_utc(), |t| t.with_timezone(&Utc))
    };
    (at(date), at(date.succ_opt().unwrap_or(date)))
}

/// Détections et enregistrements d'une journée locale.
pub async fn day(
    db: &PgPool,
    tz: chrono_tz::Tz,
    date: NaiveDate,
    camera_id: Option<Uuid>,
) -> Result<Timeline, sqlx::Error> {
    let (from, to) = day_bounds(tz, date);
    let detections = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM camera_detections
         WHERE started_at >= $1 AND started_at < $2 AND ($3::uuid IS NULL OR camera_id = $3)
         ORDER BY started_at DESC LIMIT $4"
    ))
    .bind(from)
    .bind(to)
    .bind(camera_id)
    .bind(MAX_PER_DAY)
    .fetch_all(db)
    .await?;
    Ok(Timeline {
        date,
        from,
        to,
        detections,
        recordings: recording::between(db, from, to, camera_id).await?,
    })
}

/// Favoris (les plus récents d'abord) et enregistrements qui les couvrent.
pub async fn favorites(db: &PgPool, camera_id: Option<Uuid>) -> Result<Favorites, sqlx::Error> {
    let detections: Vec<DetectionRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM camera_detections
         WHERE favorite AND ($1::uuid IS NULL OR camera_id = $1)
         ORDER BY started_at DESC LIMIT $2"
    ))
    .bind(camera_id)
    .bind(MAX_FAVORITES)
    .fetch_all(db)
    .await?;
    let recordings = recording::covering(db, &detections).await?;
    Ok(Favorites { detections, recordings })
}

/// Met des détections en favoris ou les en retire ; renvoie celles qui
/// existent. Les vidéos qui les couvrent sont copiées, ou leur copie effacée.
pub async fn set_favorite(app: &AppState, ids: &[i64], favorite: bool) -> Result<Vec<DetectionRow>, sqlx::Error> {
    let rows: Vec<DetectionRow> = sqlx::query_as(&format!(
        "UPDATE camera_detections SET favorite = $2 WHERE id = ANY($1) RETURNING {COLUMNS}"
    ))
    .bind(ids)
    .bind(favorite)
    .fetch_all(&app.db)
    .await?;
    if !rows.is_empty() {
        let ids: Vec<i64> = rows.iter().map(|d| d.id).collect();
        app.hub.publish(
            "camera_detection",
            &json!({ "action": "favorite", "ids": ids, "favorite": favorite }),
        );
        saved::request(app);
    }
    Ok(rows)
}

/// Détections choisies pour une action groupée (cases à cocher de la chronologie).
#[derive(Debug, Deserialize)]
pub struct Selection {
    pub ids: Vec<i64>,
}

/// Détections traitées au plus en une action groupée.
pub const MAX_SELECTION: usize = 500;

impl Selection {
    /// Identifiants sans doublon, entre 1 et [`MAX_SELECTION`].
    pub fn checked(mut self) -> AppResult<Vec<i64>> {
        self.ids.sort_unstable();
        self.ids.dedup();
        if self.ids.is_empty() {
            return Err(AppError::field("ids", "aucune détection sélectionnée"));
        }
        if self.ids.len() > MAX_SELECTION {
            return Err(AppError::field("ids", format!("{MAX_SELECTION} détections au plus")));
        }
        Ok(self.ids)
    }
}

/// Détections supprimées et vidéos effacées avec elles.
pub struct Deleted {
    pub detections: Vec<DetectionRow>,
    pub videos: usize,
}

/// Supprime des détections et leur photo, puis les vidéos (enregistrements
/// terminés) qui ne couvrent plus aucune détection.
pub async fn delete(app: &AppState, ids: &[i64]) -> AppResult<Deleted> {
    let detections: Vec<DetectionRow> = sqlx::query_as(&format!(
        "DELETE FROM camera_detections WHERE id = ANY($1) RETURNING {COLUMNS}"
    ))
    .bind(ids)
    .fetch_all(&app.db)
    .await?;
    if detections.is_empty() {
        return Ok(Deleted { detections, videos: 0 });
    }
    let cameras: Vec<Uuid> = detections.iter().map(|d| d.camera_id).collect();
    let starts: Vec<DateTime<Utc>> = detections.iter().map(|d| d.started_at).collect();
    let unused: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT r.id FROM recordings r
         WHERE r.status <> 'recording'
           AND EXISTS (SELECT 1 FROM UNNEST($1::uuid[], $2::timestamptz[]) AS d (camera_id, started_at) WHERE {COVERS})
           AND NOT EXISTS (SELECT 1 FROM camera_detections d WHERE {COVERS})"
    ))
    .bind(cameras)
    .bind(starts)
    .fetch_all(&app.db)
    .await?;
    let mut videos = 0;
    for id in unused {
        match recording::delete(app, id).await {
            Ok(_) => videos += 1,
            Err(e) => tracing::warn!(enregistrement = %id, erreur = %e, "vidéo d'une détection supprimée conservée"),
        }
    }
    let ids: Vec<i64> = detections.iter().map(|d| d.id).collect();
    app.hub
        .publish("camera_detection", &json!({ "action": "deleted", "ids": ids }));
    // Un favori supprimé ne protège plus la vidéo qui couvre d'autres détections.
    saved::request(app);
    Ok(Deleted { detections, videos })
}

pub async fn snapshot_of(db: &PgPool, id: i64) -> Result<Option<Vec<u8>>, sqlx::Error> {
    Ok(
        sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT snapshot FROM camera_detections WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

pub async fn purge(db: &PgPool, days: u32) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM camera_detections WHERE NOT favorite AND started_at < now() - make_interval(days => $1)",
    )
    .bind(i32::try_from(days).unwrap_or(i32::MAX))
    .execute(db)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, image::Rgb([40, 120, 200])))
            .write_to(&mut out, ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn thumbnails_keep_proportions() {
        let small = thumbnail(&jpeg(1920, 1080)).unwrap();
        let img = image::load_from_memory(&small).unwrap();
        assert_eq!((img.width(), img.height()), (480, 270));
        let tiny = image::load_from_memory(&thumbnail(&jpeg(320, 240)).unwrap()).unwrap();
        assert_eq!((tiny.width(), tiny.height()), (320, 240), "jamais agrandie");
        assert!(thumbnail(b"pas une image").is_err());
    }

    #[test]
    fn local_day_bounds() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        // Passage à l'heure d'hiver : journée de 25 heures à Paris.
        let (from, to) = day_bounds(chrono_tz::Europe::Paris, date);
        assert_eq!(from.to_rfc3339(), "2026-10-24T22:00:00+00:00");
        assert_eq!((to - from).num_hours(), 25);
    }
}
