//! Enregistrement vidéo sur événement (scénario, bouton « Enregistrer »).
//!
//! Un enregistrement active le chemin `…-rec` de la caméra pendant la durée
//! demandée (voir [`super::mediamtx`]). Un nouvel événement pendant un
//! enregistrement le prolonge au lieu d'en créer un second. À la fin, la
//! présence effective de vidéo est vérifiée auprès du serveur de relecture.
//!
//! Sans pré-enregistrement, la vidéo commence au déclenchement, après le
//! temps de connexion à la caméra (quelques secondes). Avec, l'enregistrement
//! débute `pre_record_seconds` avant l'événement : ses morceaux proviennent du
//! tampon permanent de la passerelle, conservés s'ils recouvrent la période
//! de l'enregistrement ([`keeps_segment`]).
//!
//! La relecture part d'un instant réellement enregistré ([`playback_window`]) :
//! le premier morceau peut commencer après le début théorique (connexion à la
//! caméra, tampon pas encore plein). Un enregistrement terminé est servi
//! depuis le cache local, qui permet l'avance rapide ([`super::playback`]),
//! ou depuis sa copie s'il couvre un favori ([`super::saved`]).

use std::{collections::HashSet, path::PathBuf, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    get_camera,
    mediamtx::{MediaMtxClient, PRE_HOOK_MARGIN_SECONDS, PRE_SEGMENT_SECONDS, RecordedSpan, recording_path},
    saved,
    timeline::DetectionRow,
};
use crate::{
    error::{AppError, AppResult},
    events::{Category, NewEvent, Page, Severity},
    settings::MAX_RECORDING_SECONDS,
    state::AppState,
    storage::describe_db_error,
};

pub const MIN_RECORDING_SECONDS: u32 = 10;
/// Marge de relecture avant le début et après la fin d'un enregistrement.
pub const PLAYBACK_MARGIN_SECONDS: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveRecording {
    pub id: Uuid,
    pub started_at: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RecordingRow {
    pub id: Uuid,
    pub camera_id: Option<Uuid>,
    /// Chemin de relecture (MediaMTX).
    pub path_name: String,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub status: String,
    pub reason: String,
    pub source: String,
    pub error: Option<String>,
    /// Taille de la copie de la vidéo (favoris), absente sans copie.
    pub saved_bytes: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RecordInput {
    #[serde(default)]
    pub seconds: Option<u32>,
    #[serde(default)]
    pub reason: Option<String>,
}

pub(super) const COLUMNS: &str =
    "id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source, error, saved_bytes";

/// Condition SQL : l'enregistrement `r` couvre le début de la détection `d`
/// (à 30 s près : la vidéo démarre après l'événement).
pub(super) const COVERS: &str = "r.camera_id = d.camera_id AND r.started_at - interval '30 seconds' <= d.started_at
    AND COALESCE(r.stopped_at, r.ends_at) >= d.started_at";

/// Durée effective : valeur demandée (ou par défaut) bornée.
pub fn clamp_seconds(requested: Option<u32>, default: u32) -> u32 {
    requested
        .unwrap_or(default)
        .clamp(MIN_RECORDING_SECONDS, MAX_RECORDING_SECONDS)
}

/// Fin prolongée, plafonnée à la durée maximale depuis le début.
pub fn extended_until(active: &ActiveRecording, requested_until: DateTime<Utc>) -> DateTime<Utc> {
    let cap = active.started_at + chrono::Duration::seconds(MAX_RECORDING_SECONDS.into());
    requested_until.max(active.until).min(cap)
}

/// Délai avant de vérifier la vidéo d'un enregistrement terminé : le temps
/// que la passerelle close le dernier morceau et, avec pré-enregistrement,
/// que son crochet l'ait conservé.
pub fn finalize_delay(pre_record_seconds: u32) -> Duration {
    if pre_record_seconds == 0 {
        Duration::from_secs(4)
    } else {
        Duration::from_secs(u64::from(
            PRE_SEGMENT_SECONDS + pre_record_seconds + PRE_HOOK_MARGIN_SECONDS + 5,
        ))
    }
}

/// Un morceau du tampon `[end - duration, end]` recouvre-t-il un
/// enregistrement du chemin `rec_path` (pré-enregistrement compris) ?
pub async fn keeps_segment(
    db: &PgPool,
    rec_path: &str,
    end: DateTime<Utc>,
    duration_seconds: f64,
) -> Result<bool, sqlx::Error> {
    let start = end - chrono::Duration::milliseconds((duration_seconds * 1000.0).round() as i64);
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM recordings
         WHERE path_name = $1 AND started_at < $3 AND COALESCE(stopped_at, ends_at) > $2)",
    )
    .bind(rec_path)
    .bind(start)
    .bind(end)
    .fetch_one(db)
    .await
}

fn publish_status(app: &AppState, camera_id: Uuid) {
    app.hub.publish(
        "camera_status",
        &json!({ "camera_id": camera_id, "status": app.cameras.status(camera_id) }),
    );
}

/// Démarre (ou prolonge) l'enregistrement d'une caméra.
pub async fn start(
    app: &AppState,
    camera_id: Uuid,
    seconds: Option<u32>,
    reason: &str,
    source: &str,
) -> AppResult<RecordingRow> {
    let settings = app.settings.get().cameras;
    if !settings.recording_enabled {
        return Err(AppError::Conflict(
            "l'enregistrement vidéo est désactivé (Configuration › Caméras)".into(),
        ));
    }
    if app.cameras.client.is_none() {
        return Err(AppError::Unavailable("passerelle vidéo désactivée".into()));
    }
    let cam = get_camera(&app.db, camera_id)
        .await?
        .ok_or_else(|| AppError::not_found("caméra"))?;
    if !cam.enabled {
        return Err(AppError::Conflict("caméra désactivée".into()));
    }
    let reason: String = reason.trim().chars().take(200).collect();
    let reason = if reason.is_empty() {
        "Enregistrement".to_string()
    } else {
        reason
    };
    let now = Utc::now();
    let seconds = clamp_seconds(seconds, settings.recording_default_seconds);
    let requested_until = now + chrono::Duration::seconds(seconds.into());
    let pre = settings.pre_record_seconds;

    // Réservation sous verrou : deux événements simultanés ne créent qu'un enregistrement.
    let (active, extended) = {
        let mut map = app.cameras.recordings.lock().expect("verrou enregistrements");
        match map.get_mut(&camera_id) {
            Some(active) => {
                active.until = extended_until(active, requested_until);
                (*active, true)
            }
            None => {
                let active = ActiveRecording {
                    id: Uuid::new_v4(),
                    started_at: now - chrono::Duration::seconds(pre.into()),
                    until: requested_until,
                };
                map.insert(camera_id, active);
                (active, false)
            }
        }
    };

    let row: Result<RecordingRow, sqlx::Error> = if extended {
        sqlx::query_as(&format!(
            "UPDATE recordings SET ends_at = $2 WHERE id = $1 RETURNING {COLUMNS}"
        ))
        .bind(active.id)
        .bind(active.until)
        .fetch_one(&app.db)
        .await
    } else {
        sqlx::query_as(&format!(
            "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
             VALUES ($1, $2, $3, $4, $5, 'recording', $6, $7) RETURNING {COLUMNS}"
        ))
        .bind(active.id)
        .bind(camera_id)
        .bind(recording_path(&cam.path_name))
        .bind(active.started_at)
        .bind(active.until)
        .bind(&reason)
        .bind(source)
        .fetch_one(&app.db)
        .await
    };
    let row = match row {
        Ok(r) => r,
        Err(e) => {
            if !extended {
                app.cameras
                    .recordings
                    .lock()
                    .expect("verrou enregistrements")
                    .remove(&camera_id);
            }
            return Err(e.into());
        }
    };

    if !extended {
        app.cameras.request_sync();
        app.events.emit(
            NewEvent::new(
                Category::Camera,
                Severity::Info,
                source,
                if pre > 0 {
                    format!(
                        "Enregistrement de « {} » démarré ({pre} s avant l'événement, {seconds} s après) : {reason}",
                        cam.name
                    )
                } else {
                    format!("Enregistrement de « {} » démarré ({seconds} s) : {reason}", cam.name)
                },
            )
            .camera(camera_id),
        );
    }
    publish_status(app, camera_id);
    app.hub.publish(
        "recording",
        &json!({ "action": if extended { "extended" } else { "started" }, "recording": row }),
    );
    Ok(row)
}

/// Arrête l'enregistrement en cours (il sera finalisé par la tâche de fond).
pub fn stop(app: &AppState, camera_id: Uuid) -> AppResult<()> {
    let mut map = app.cameras.recordings.lock().expect("verrou enregistrements");
    let active = map
        .get_mut(&camera_id)
        .ok_or_else(|| AppError::Conflict("aucun enregistrement en cours pour cette caméra".into()))?;
    active.until = Utc::now();
    Ok(())
}

pub async fn list(
    db: &PgPool,
    camera_id: Option<Uuid>,
    limit: i64,
    offset: i64,
) -> Result<Page<RecordingRow>, sqlx::Error> {
    let limit = limit.clamp(1, 100);
    let offset = offset.max(0);
    let mut items: Vec<RecordingRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM recordings WHERE ($1::uuid IS NULL OR camera_id = $1)
         ORDER BY started_at DESC LIMIT $2 OFFSET $3"
    ))
    .bind(camera_id)
    .bind(limit + 1)
    .bind(offset)
    .fetch_all(db)
    .await?;
    let has_more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    Ok(Page {
        items,
        limit,
        offset,
        has_more,
    })
}

/// Enregistrements qui chevauchent `[from, to)`, du plus ancien au plus récent.
pub async fn between(
    db: &PgPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    camera_id: Option<Uuid>,
) -> Result<Vec<RecordingRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM recordings
         WHERE started_at < $2 AND COALESCE(stopped_at, ends_at) > $1 AND ($3::uuid IS NULL OR camera_id = $3)
         ORDER BY started_at LIMIT 500"
    ))
    .bind(from)
    .bind(to)
    .bind(camera_id)
    .fetch_all(db)
    .await
}

/// Enregistrements de la caméra d'une détection qui couvrent son début (à
/// 30 s près : la vidéo démarre après l'événement), du plus ancien au plus récent.
pub async fn covering(db: &PgPool, detections: &[DetectionRow]) -> Result<Vec<RecordingRow>, sqlx::Error> {
    if detections.is_empty() {
        return Ok(Vec::new());
    }
    let cameras: Vec<Uuid> = detections.iter().map(|d| d.camera_id).collect();
    let starts: Vec<DateTime<Utc>> = detections.iter().map(|d| d.started_at).collect();
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM recordings r
         WHERE EXISTS (SELECT 1 FROM UNNEST($1::uuid[], $2::timestamptz[]) AS d (camera_id, started_at) WHERE {COVERS})
         ORDER BY started_at LIMIT 1000"
    ))
    .bind(cameras)
    .bind(starts)
    .fetch_all(db)
    .await
}

/// Début et durée (s) de la relecture d'un enregistrement, d'après les plages
/// enregistrées sur sa période marges comprises (`spans`, bornées à cette
/// période par le serveur de relecture).
///
/// MediaMTX ne sert une vidéo que si son début tombe dans un morceau : avant
/// le premier morceau de l'enregistrement, il repart du morceau d'un
/// enregistrement précédent, n'y trouve aucune image et répond 404. Une plage
/// qui se termine avant le début (fin de l'enregistrement précédent, dans la
/// marge) est ignorée : la relecture s'arrêterait au trou qui la suit.
pub fn playback_window(row: &RecordingRow, spans: &[RecordedSpan]) -> Option<(DateTime<Utc>, f64)> {
    let margin = chrono::Duration::seconds(PLAYBACK_MARGIN_SECONDS);
    let end = row.stopped_at.unwrap_or(row.ends_at);
    let first = spans.iter().find(|s| s.overlaps(row.started_at, end))?;
    let start = first.start.max(row.started_at - margin);
    let duration = (end + margin - start).num_milliseconds() as f64 / 1000.0;
    Some((start, duration))
}

/// Vidéo d'un enregistrement.
pub enum Video {
    /// Enregistrement terminé : copie d'un favori ou fichier du cache local,
    /// avance rapide possible.
    File(PathBuf),
    /// Enregistrement en cours : relecture directe par la passerelle (relayée
    /// par nginx après contrôle de session), sans avance rapide.
    Redirect(String),
}

async fn get(db: &PgPool, id: Uuid) -> AppResult<RecordingRow> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM recordings WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("enregistrement"))
}

/// Début et durée (s) de la vidéo d'un enregistrement chez la passerelle.
pub(super) async fn playback_range(client: &MediaMtxClient, row: &RecordingRow) -> AppResult<(DateTime<Utc>, f64)> {
    let margin = chrono::Duration::seconds(PLAYBACK_MARGIN_SECONDS);
    let spans = client
        .recorded_spans(
            &row.path_name,
            row.started_at - margin,
            row.stopped_at.unwrap_or(row.ends_at) + margin,
        )
        .await
        .map_err(AppError::Unavailable)?;
    playback_window(row, &spans).ok_or_else(|| AppError::NotFound("aucune vidéo pour cet enregistrement".into()))
}

pub async fn video(app: &AppState, id: Uuid) -> AppResult<Video> {
    let row = get(&app.db, id).await?;
    if row.saved_bytes.is_some() {
        let file = saved::file(app, id);
        if tokio::fs::try_exists(&file).await.unwrap_or(false) {
            return Ok(Video::File(file));
        }
    }
    let finished = row.status != "recording";
    let cached = if finished {
        app.cameras.videos.cached(id).await
    } else {
        None
    };
    if let Some(file) = cached {
        return Ok(Video::File(file));
    }
    let client = gateway(app)?;
    let (start, duration) = playback_range(client, &row).await?;
    if finished {
        let file = app
            .cameras
            .videos
            .fetch(client, &row.path_name, id, start, duration)
            .await
            .map_err(AppError::Unavailable)?;
        return Ok(Video::File(file));
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("path", &row.path_name)
        .append_pair("start", &start.to_rfc3339_opts(SecondsFormat::Micros, true))
        .append_pair("duration", &format!("{duration:.3}"))
        .append_pair("format", "mp4")
        .finish();
    Ok(Video::Redirect(format!("/media/playback/get?{query}")))
}

pub(super) fn gateway(app: &AppState) -> AppResult<&MediaMtxClient> {
    app.cameras
        .client
        .as_ref()
        .ok_or_else(|| AppError::Unavailable("passerelle vidéo désactivée".into()))
}

/// Supprime un enregistrement terminé, puis ses morceaux vidéo que plus aucun
/// enregistrement ne recouvre. La ligne est effacée d'abord : avec
/// pré-enregistrement, le crochet de fin de morceau relierait de nouveau un
/// morceau du tampon tant qu'elle existe ([`keeps_segment`]).
pub async fn delete(app: &AppState, id: Uuid) -> AppResult<RecordingRow> {
    let deleted: Option<RecordingRow> = sqlx::query_as(&format!(
        "DELETE FROM recordings WHERE id = $1 AND status <> 'recording' RETURNING {COLUMNS}"
    ))
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(row) = deleted else {
        get(&app.db, id).await?;
        return Err(AppError::Conflict(
            "enregistrement en cours : arrêtez-le et attendez la fin de sa vérification".into(),
        ));
    };
    app.cameras.videos.remove(id).await;
    if row.saved_bytes.is_some() {
        saved::remove(app, id).await;
    }
    let cleanup = match &app.cameras.client {
        Some(client) => delete_segments(&app.db, client, &row).await,
        None => Ok(()),
    };
    if let Err(e) = cleanup {
        let mut event = NewEvent::new(
            Category::Camera,
            Severity::Warning,
            "recording",
            format!("Vidéo d'un enregistrement supprimé non effacée ({e}) : elle le sera à la fin de sa conservation"),
        );
        if let Some(camera_id) = row.camera_id {
            event = event.camera(camera_id);
        }
        app.events.emit(event);
    }
    app.hub.publish(
        "recording",
        &json!({ "action": "deleted", "id": row.id, "camera_id": row.camera_id }),
    );
    Ok(row)
}

/// Efface les morceaux de la période d'un enregistrement (déjà supprimé en
/// base) qu'aucun autre enregistrement ne recouvre.
async fn delete_segments(db: &PgPool, client: &MediaMtxClient, row: &RecordingRow) -> Result<(), String> {
    let end = row.stopped_at.unwrap_or(row.ends_at);
    let mut deleted = 0;
    for segment in client.recording_segments(&row.path_name).await? {
        if !segment.overlaps(row.started_at, end) {
            continue;
        }
        let shared = keeps_segment(db, &row.path_name, segment.end(), segment.duration)
            .await
            .map_err(|e| describe_db_error(&e))?;
        if !shared {
            client.delete_segment(&row.path_name, segment.start).await?;
            deleted += 1;
        }
    }
    tracing::debug!(enregistrement = %row.id, morceaux = deleted, "vidéo effacée");
    Ok(())
}

/// Vérifie la présence de vidéo puis clôt l'enregistrement en base.
async fn finalize(app: AppState, camera_id: Uuid, active: ActiveRecording, stopped_at: DateTime<Utc>) {
    tokio::time::sleep(finalize_delay(app.settings.get().cameras.pre_record_seconds)).await;
    let path: Option<String> = sqlx::query_scalar("SELECT path_name FROM recordings WHERE id = $1")
        .bind(active.id)
        .fetch_optional(&app.db)
        .await
        .ok()
        .flatten();
    let verdict = match (&app.cameras.client, path) {
        (Some(client), Some(path)) => match client
            .recorded_spans(
                &path,
                active.started_at - chrono::Duration::seconds(5),
                stopped_at + chrono::Duration::seconds(5),
            )
            .await
        {
            Ok(spans) if spans.iter().any(|s| s.duration > 0.5) => Ok(()),
            Ok(_) => Err("aucune vidéo reçue (caméra injoignable ou flux indisponible)".to_string()),
            Err(e) => Err(format!("vérification impossible : {e}")),
        },
        _ => Err("passerelle vidéo indisponible".into()),
    };
    let (status, error) = match &verdict {
        Ok(()) => ("completed", None),
        Err(e) => ("failed", Some(e.clone())),
    };
    let result = sqlx::query(
        "UPDATE recordings SET status = $2, stopped_at = $3, ends_at = LEAST(ends_at, $3), error = $4 WHERE id = $1",
    )
    .bind(active.id)
    .bind(status)
    .bind(stopped_at)
    .bind(&error)
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        tracing::warn!(erreur = %describe_db_error(&e), "enregistrement non finalisé en base");
    }
    if let Some(error) = error {
        app.events.emit(
            NewEvent::new(
                Category::Camera,
                Severity::Warning,
                "recording",
                format!("Enregistrement vidéo en échec : {error}"),
            )
            .camera(camera_id),
        );
    }
    app.hub.publish(
        "recording",
        &json!({ "action": "finished", "id": active.id, "camera_id": camera_id, "status": status }),
    );
    if status == "completed" {
        saved::request(&app);
    }
}

/// Efface les enregistrements terminés plus anciens que la durée de
/// conservation, sauf ceux dont la vidéo est copiée (favoris).
pub async fn purge(db: &PgPool, days: u32) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM recordings
         WHERE status <> 'recording' AND saved_bytes IS NULL AND started_at < now() - make_interval(days => $1)",
    )
    .bind(i32::try_from(days).unwrap_or(i32::MAX))
    .execute(db)
    .await?
    .rows_affected())
}

/// Arrête les enregistrements arrivés à échéance ; applique la rétention.
pub async fn run_recording_watch(app: AppState, shutdown: CancellationToken) {
    app.cameras.videos.clear().await;
    // Enregistrements interrompus par un redémarrage du backend.
    if let Err(e) = sqlx::query(
        "UPDATE recordings SET status = 'interrupted', stopped_at = COALESCE(stopped_at, now()),
            error = 'interrompu par un redémarrage du service' WHERE status = 'recording'",
    )
    .execute(&app.db)
    .await
    {
        tracing::warn!(erreur = %describe_db_error(&e), "reprise des enregistrements impossible");
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut last_purge = std::time::Instant::now() - Duration::from_secs(3600);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = shutdown.cancelled() => return,
        }
        let now = Utc::now();
        let disabled = !app.settings.get().cameras.recording_enabled;
        let expired: Vec<(Uuid, ActiveRecording)> = {
            let mut map = app.cameras.recordings.lock().expect("verrou enregistrements");
            let ids: HashSet<Uuid> = map
                .iter()
                .filter(|(_, r)| disabled || r.until <= now)
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| map.remove(&id).map(|r| (id, r)))
                .collect()
        };
        if !expired.is_empty() {
            app.cameras.request_sync();
        }
        for (camera_id, active) in expired {
            publish_status(&app, camera_id);
            tokio::spawn(finalize(app.clone(), camera_id, active, now));
        }
        if last_purge.elapsed() >= Duration::from_secs(3600) {
            last_purge = std::time::Instant::now();
            if let Err(e) = purge(&app.db, app.settings.get().cameras.recording_retention_days).await {
                tracing::warn!(erreur = %describe_db_error(&e), "purge des enregistrements impossible");
            }
            if let Err(e) = super::timeline::purge(&app.db, app.settings.get().cameras.recording_retention_days).await {
                tracing::warn!(erreur = %describe_db_error(&e), "purge des détections impossible");
            }
            // Copies des favoris en échec (passerelle injoignable) : nouvel essai.
            saved::request(&app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_bounded() {
        assert_eq!(clamp_seconds(None, 60), 60);
        assert_eq!(clamp_seconds(Some(1), 60), MIN_RECORDING_SECONDS);
        assert_eq!(clamp_seconds(Some(99_999), 60), MAX_RECORDING_SECONDS);
    }

    #[test]
    fn verification_waits_for_the_buffer_hook() {
        assert_eq!(finalize_delay(0), Duration::from_secs(4));
        // Morceau de 4 s, attente du crochet (10 + 10 s), marge de 5 s.
        assert_eq!(finalize_delay(10), Duration::from_secs(29));
    }

    #[test]
    fn playback_starts_where_video_was_actually_recorded() {
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let span = |start: &str, duration: f64| RecordedSpan {
            start: at(start),
            duration,
        };
        let rec = RecordingRow {
            id: Uuid::new_v4(),
            camera_id: None,
            path_name: "cam-abc-rec".into(),
            started_at: at("2026-10-30T23:11:53.628056Z"),
            ends_at: at("2026-10-30T23:12:53.628056Z"),
            stopped_at: None,
            status: "completed".into(),
            reason: "Mouvement".into(),
            source: "user:admin".into(),
            error: None,
            saved_bytes: None,
        };
        // Sans pré-enregistrement : vidéo reçue après la connexion à la caméra.
        assert_eq!(
            playback_window(&rec, &[span("2026-10-30T23:11:53.875606Z", 61.0)]),
            Some((at("2026-10-30T23:11:53.875606Z"), 61.752))
        );
        // Avec pré-enregistrement : morceau antérieur, plage bornée à la marge.
        assert_eq!(
            playback_window(&rec, &[span("2026-10-30T23:11:51.628056Z", 64.0)]),
            Some((at("2026-10-30T23:11:51.628056Z"), 64.0))
        );
        // Fin d'un enregistrement précédent dans la marge : ignorée.
        let stopped = RecordingRow {
            stopped_at: Some(at("2026-10-30T23:12:23.628056Z")),
            ..rec.clone()
        };
        assert_eq!(
            playback_window(
                &stopped,
                &[
                    span("2026-10-30T23:11:51.628056Z", 1.0),
                    span("2026-10-30T23:11:54Z", 31.0)
                ]
            ),
            Some((at("2026-10-30T23:11:54Z"), 31.628))
        );
        // Aucune vidéo pendant l'enregistrement.
        assert_eq!(playback_window(&rec, &[span("2026-10-30T23:11:51.628056Z", 1.0)]), None);
        assert_eq!(playback_window(&rec, &[]), None);
    }

    #[test]
    fn extension_never_shortens_and_is_capped() {
        let t0 = Utc::now();
        let active = ActiveRecording {
            id: Uuid::new_v4(),
            started_at: t0,
            until: t0 + chrono::Duration::seconds(120),
        };
        assert_eq!(
            extended_until(&active, t0 + chrono::Duration::seconds(60)),
            active.until
        );
        assert_eq!(
            extended_until(&active, t0 + chrono::Duration::seconds(300)),
            t0 + chrono::Duration::seconds(300)
        );
        assert_eq!(
            extended_until(&active, t0 + chrono::Duration::seconds(99_999)),
            t0 + chrono::Duration::seconds(MAX_RECORDING_SECONDS.into())
        );
    }
}
