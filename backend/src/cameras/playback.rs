//! Cache local des vidéos relues, pour l'avance rapide.
//!
//! Le serveur de relecture de MediaMTX produit le MP4 à la volée, sans taille
//! annoncée ni requêtes partielles (`Accept-Ranges: none`) : le navigateur ne
//! peut pas se placer à un autre instant de la vidéo. La vidéo d'un
//! enregistrement terminé est donc téléchargée une fois dans ce cache, puis
//! servie par le backend avec requêtes partielles. Le cache est borné en
//! taille et en âge, et vidé au démarrage.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::mediamtx::MediaMtxClient;

/// Taille maximale du cache (vidéo 4K : environ 25 Mo par minute). La vidéo
/// qui vient d'être téléchargée est conservée même si elle la dépasse seule.
pub const CACHE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Une vidéo qui n'a pas été relue depuis ce délai est effacée.
pub const CACHE_TTL: Duration = Duration::from_secs(3600);
/// Taille maximale d'une vidéo (30 min en 4K, avec une large marge).
const MAX_VIDEO_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub struct VideoCache {
    dir: PathBuf,
    /// Un téléchargement à la fois ; un second lecteur réutilise le fichier.
    lock: Arc<tokio::sync::Mutex<()>>,
}

/// Fichier partiel, effacé s'il n'a pas été renommé (échec, interruption).
struct PartFile(PathBuf);

impl Drop for PartFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl VideoCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    fn file(&self, id: Uuid) -> PathBuf {
        self.dir.join(format!("{id}.mp4"))
    }

    /// Vidéo déjà en cache (marquée comme relue).
    pub async fn cached(&self, id: Uuid) -> Option<PathBuf> {
        let file = self.file(id);
        let touched = file.clone();
        let found = tokio::task::spawn_blocking(move || {
            std::fs::File::options()
                .append(true)
                .open(&touched)
                .and_then(|f| f.set_modified(SystemTime::now()))
                .is_ok()
        })
        .await
        .unwrap_or(false);
        found.then_some(file)
    }

    /// Télécharge la vidéo d'un enregistrement terminé depuis la passerelle.
    /// La tâche est détachée : un lecteur qui abandonne ne l'interrompt pas,
    /// le fichier servira à la requête suivante.
    pub async fn fetch(
        &self,
        client: &MediaMtxClient,
        path_name: &str,
        id: Uuid,
        start: DateTime<Utc>,
        duration_seconds: f64,
    ) -> Result<PathBuf, String> {
        let (dir, lock, file) = (self.dir.clone(), self.lock.clone(), self.file(id));
        let (client, path_name) = (client.clone(), path_name.to_string());
        tokio::spawn(async move {
            let _guard = lock.lock().await;
            if tokio::fs::try_exists(&file).await.unwrap_or(false) {
                return Ok(file);
            }
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|e| format!("cache vidéo : {e}"))?;
            let part = PartFile(dir.join(format!("{id}.part")));
            let size = client
                .download_mp4(&path_name, start, duration_seconds, &part.0, MAX_VIDEO_BYTES)
                .await?;
            tokio::fs::rename(&part.0, &file)
                .await
                .map_err(|e| format!("cache vidéo : {e}"))?;
            tracing::debug!(enregistrement = %id, octets = size, "vidéo mise en cache");
            evict(&dir, &file).await;
            Ok(file)
        })
        .await
        .map_err(|e| format!("cache vidéo : {e}"))?
    }

    /// Efface la vidéo d'un enregistrement (après un téléchargement en cours).
    pub async fn remove(&self, id: Uuid) {
        let _guard = self.lock.lock().await;
        let _ = tokio::fs::remove_file(self.file(id)).await;
    }

    /// Vide le cache (démarrage : fichiers d'une exécution précédente).
    pub async fn clear(&self) {
        let _guard = self.lock.lock().await;
        let _ = tokio::fs::remove_dir_all(&self.dir).await;
    }
}

/// Vidéos à effacer : non relues depuis `ttl`, puis les moins récemment
/// relues tant que le cache dépasse `max_bytes`. `keep` est conservée.
fn evictions(
    mut entries: Vec<(PathBuf, u64, SystemTime)>,
    keep: &Path,
    now: SystemTime,
    max_bytes: u64,
    ttl: Duration,
) -> Vec<PathBuf> {
    entries.sort_by_key(|(path, _, modified)| (path != keep, std::cmp::Reverse(*modified)));
    let mut total = 0;
    let mut evicted = Vec::new();
    for (path, size, modified) in entries {
        let expired = now.duration_since(modified).unwrap_or_default() > ttl;
        if path != keep && (expired || total + size > max_bytes) {
            evicted.push(path);
        } else {
            total += size;
        }
    }
    evicted
}

async fn evict(dir: &Path, keep: &Path) {
    let mut entries = Vec::new();
    if let Ok(mut list) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = list.next_entry().await {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e == "mp4") {
                continue;
            }
            if let Ok(meta) = entry.metadata().await {
                entries.push((path, meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        }
    }
    for path in evictions(entries, keep, SystemTime::now(), CACHE_MAX_BYTES, CACHE_TTL) {
        let _ = tokio::fs::remove_file(path).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_drops_stale_then_least_recent_videos() {
        let now = SystemTime::now();
        let ago = |s: u64| now - Duration::from_secs(s);
        let p = |n: &str| PathBuf::from(format!("/cache/{n}.mp4"));
        let entries = vec![
            (p("nouvelle"), 600, ago(0)),
            (p("relue"), 300, ago(60)),
            (p("ancienne"), 300, ago(120)),
            (p("expiree"), 10, ago(7200)),
        ];
        let mut evicted = evictions(entries.clone(), &p("nouvelle"), now, 1000, CACHE_TTL);
        evicted.sort();
        assert_eq!(evicted, vec![p("ancienne"), p("expiree")]);
        // La vidéo demandée reste, même plus grande que le cache.
        assert_eq!(evictions(entries, &p("nouvelle"), now, 100, CACHE_TTL).len(), 3);
    }
}
