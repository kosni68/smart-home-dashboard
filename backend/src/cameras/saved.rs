//! Copie des vidéos des favoris.
//!
//! La passerelle efface les morceaux vidéo à la fin de la durée de
//! conservation, sans exception possible. La vidéo d'un enregistrement terminé
//! qui couvre une détection en favoris est donc copiée dans `SAVED_VIDEOS_DIR`
//! (volume persistant), puis servie depuis cette copie ; l'enregistrement
//! n'est plus purgé. La copie est effacée dès que plus aucun favori ne couvre
//! l'enregistrement. Une copie en échec (passerelle injoignable) est retentée
//! à la synchronisation suivante, au moins toutes les heures.

use std::{collections::HashSet, path::PathBuf};

use serde_json::json;
use uuid::Uuid;

use super::recording::{self, COLUMNS, COVERS, RecordingRow};
use crate::{state::AppState, storage::describe_db_error};

/// Taille maximale d'une copie (30 min en 4K, avec une large marge).
const MAX_SAVED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Copie de la vidéo d'un enregistrement.
pub fn file(app: &AppState, id: Uuid) -> PathBuf {
    app.config.saved_videos_dir.join(format!("{id}.mp4"))
}

/// Efface la copie de la vidéo d'un enregistrement.
pub async fn remove(app: &AppState, id: Uuid) {
    if let Err(e) = tokio::fs::remove_file(file(app, id)).await {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(enregistrement = %id, erreur = %e, "copie de vidéo non effacée");
        }
    }
}

/// Synchronise les copies en tâche de fond (favoris modifiés, enregistrement terminé).
pub fn request(app: &AppState) {
    let app = app.clone();
    tokio::spawn(async move { sync(&app).await });
}

/// Efface les copies que plus aucun favori ne couvre, puis copie les vidéos
/// des favoris qui n'en ont pas encore.
pub async fn sync(app: &AppState) {
    let _guard = app.cameras.saving.lock().await;
    if let Err(e) = drop_unused(app).await {
        tracing::warn!(erreur = %describe_db_error(&e), "copies de vidéos inutiles non effacées");
    }
    if let Err(e) = forget_missing(app).await {
        tracing::warn!(erreur = %describe_db_error(&e), "copies de vidéos non vérifiées");
    }
    if app.cameras.client.is_some() {
        let pending: Result<Vec<RecordingRow>, sqlx::Error> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM recordings r
             WHERE r.status = 'completed' AND r.saved_bytes IS NULL
               AND EXISTS (SELECT 1 FROM camera_detections d WHERE d.favorite AND {COVERS})
             ORDER BY r.started_at"
        ))
        .fetch_all(&app.db)
        .await;
        match pending {
            Ok(rows) => {
                for row in rows {
                    match save(app, &row).await {
                        Ok(bytes) => {
                            tracing::info!(enregistrement = %row.id, octets = bytes, "vidéo d'un favori copiée");
                            app.hub.publish(
                                "recording",
                                &json!({ "action": "saved", "id": row.id, "camera_id": row.camera_id }),
                            );
                        }
                        Err(e) => {
                            tracing::warn!(enregistrement = %row.id, erreur = %e, "vidéo d'un favori non copiée")
                        }
                    }
                }
            }
            Err(e) => tracing::warn!(erreur = %describe_db_error(&e), "vidéos des favoris non recherchées"),
        }
    }
    remove_orphans(app).await;
}

async fn drop_unused(app: &AppState) -> Result<(), sqlx::Error> {
    let dropped: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(&format!(
        "UPDATE recordings r SET saved_bytes = NULL
         WHERE r.saved_bytes IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM camera_detections d WHERE d.favorite AND {COVERS})
         RETURNING r.id, r.camera_id"
    ))
    .fetch_all(&app.db)
    .await?;
    for (id, camera_id) in dropped {
        remove(app, id).await;
        app.hub.publish(
            "recording",
            &json!({ "action": "unsaved", "id": id, "camera_id": camera_id }),
        );
    }
    Ok(())
}

/// Copies absentes du dossier (base restaurée sans le volume) : à refaire
/// tant que la passerelle a encore la vidéo.
async fn forget_missing(app: &AppState) -> Result<(), sqlx::Error> {
    let saved: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM recordings WHERE saved_bytes IS NOT NULL")
        .fetch_all(&app.db)
        .await?;
    for id in saved {
        if !tokio::fs::try_exists(file(app, id)).await.unwrap_or(true) {
            tracing::warn!(enregistrement = %id, "copie de vidéo absente du dossier, à refaire");
            sqlx::query("UPDATE recordings SET saved_bytes = NULL WHERE id = $1")
                .bind(id)
                .execute(&app.db)
                .await?;
        }
    }
    Ok(())
}

/// Télécharge la vidéo depuis la passerelle (fichier partiel renommé à la fin).
async fn save(app: &AppState, row: &RecordingRow) -> Result<u64, String> {
    let client = recording::gateway(app).map_err(|e| e.to_string())?;
    let (start, duration) = recording::playback_range(client, row)
        .await
        .map_err(|e| e.to_string())?;
    let dir = &app.config.saved_videos_dir;
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("dossier des copies : {e}"))?;
    let part = dir.join(format!("{}.part", row.id));
    let size = match client
        .download_mp4(&row.path_name, start, duration, &part, MAX_SAVED_BYTES)
        .await
    {
        Ok(size) => size,
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
    };
    tokio::fs::rename(&part, file(app, row.id))
        .await
        .map_err(|e| format!("dossier des copies : {e}"))?;
    let updated = sqlx::query("UPDATE recordings SET saved_bytes = $2 WHERE id = $1")
        .bind(row.id)
        .bind(i64::try_from(size).unwrap_or(i64::MAX))
        .execute(&app.db)
        .await
        .map_err(|e| describe_db_error(&e))?
        .rows_affected();
    if updated == 0 {
        remove(app, row.id).await;
        return Err("enregistrement supprimé pendant la copie".into());
    }
    Ok(size)
}

/// Nom de fichier d'une copie ou d'une copie partielle : `<uuid>.mp4|part`.
fn copy_id(name: &str) -> Option<Uuid> {
    let (stem, ext) = name.rsplit_once('.')?;
    matches!(ext, "mp4" | "part").then(|| stem.parse().ok()).flatten()
}

/// Efface les fichiers de copie sans enregistrement copié (copie interrompue
/// par un arrêt, enregistrement supprimé). Les autres fichiers sont ignorés.
async fn remove_orphans(app: &AppState) {
    let saved: HashSet<Uuid> = match sqlx::query_scalar("SELECT id FROM recordings WHERE saved_bytes IS NOT NULL")
        .fetch_all(&app.db)
        .await
    {
        Ok(ids) => ids.into_iter().collect(),
        Err(_) => return,
    };
    let Ok(mut list) = tokio::fs::read_dir(&app.config.saved_videos_dir).await else {
        return;
    };
    while let Ok(Some(entry)) = list.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = copy_id(&name) else { continue };
        if name.ends_with(".part") || !saved.contains(&id) {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_copy_files_are_recognised() {
        let id = Uuid::new_v4();
        assert_eq!(copy_id(&format!("{id}.mp4")), Some(id));
        assert_eq!(copy_id(&format!("{id}.part")), Some(id));
        assert_eq!(copy_id(&format!("{id}.txt")), None);
        assert_eq!(copy_id("notes.mp4"), None);
        assert_eq!(copy_id("lost+found"), None);
    }
}
