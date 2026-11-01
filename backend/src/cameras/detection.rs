//! Détection d'activité par les caméras (mouvement, personne) à partir de
//! leurs événements ONVIF, ou du mouvement par analyse de l'image pour les
//! caméras qui en sont dépourvues (voir [`super::motion`]) : état affiché en
//! direct, journal et déclencheurs des scénarios.
//!
//! Une tâche d'écoute par caméra (abonnement « pull-point » ou lecture du
//! flux) ; en cas d'échec, nouvelle tentative après un délai croissant
//! (10 s à 5 min). L'état est conservé en mémoire : il repart de zéro au
//! redémarrage.

use std::{
    collections::{HashMap, hash_map::Entry},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    CameraRow, camera_credentials, get_camera, list_cameras, motion,
    onvif::{Detection, OnvifClient, OnvifEvent},
    timeline,
};
use crate::{
    events::{Category, NewEvent, Severity},
    netguard::parse_stream_url,
    state::AppState,
};

/// Un état « actif » sans nouvelle de la caméra depuis ce délai est abandonné
/// (caméras qui n'envoient pas la fin de l'événement).
pub const RESET_AFTER_SECONDS: i64 = 600;
/// Source des événements ONVIF dans le journal.
const ONVIF_SOURCE: &str = "onvif";

/// État de détection d'une caméra.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CameraActivity {
    /// Abonnement aux événements actif.
    pub listening: bool,
    pub listening_since: Option<DateTime<Utc>>,
    pub motion: bool,
    pub person: bool,
    /// Dernière activité observée (début, poursuite ou fin).
    pub last_motion_at: Option<DateTime<Utc>>,
    pub last_person_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

impl CameraActivity {
    fn slot_mut(&mut self, d: Detection) -> (&mut bool, &mut Option<DateTime<Utc>>) {
        match d {
            Detection::Motion => (&mut self.motion, &mut self.last_motion_at),
            Detection::Person => (&mut self.person, &mut self.last_person_at),
        }
    }

    pub fn state(&self, d: Detection) -> (bool, Option<DateTime<Utc>>) {
        match d {
            Detection::Motion => (self.motion, self.last_motion_at),
            Detection::Person => (self.person, self.last_person_at),
        }
    }

    /// Activité observée dans les `minutes` dernières minutes. Erreur si la
    /// caméra n'est pas écoutée, ou depuis trop peu de temps pour conclure à
    /// l'absence d'activité.
    pub fn recent(&self, d: Detection, minutes: u32, now: DateTime<Utc>) -> Result<bool, String> {
        if !self.listening {
            return Err("événements de la caméra indisponibles".into());
        }
        let window = chrono::Duration::minutes(i64::from(minutes));
        let (active, last) = self.state(d);
        if active || last.is_some_and(|t| now - t <= window) {
            return Ok(true);
        }
        if self.listening_since.is_none_or(|s| now - s < window) {
            return Err(format!("caméra écoutée depuis moins de {minutes} min"));
        }
        Ok(false)
    }

    /// Applique un événement ; renvoie (état modifié, début d'activité).
    pub fn apply(&mut self, event: &OnvifEvent, now: DateTime<Utc>) -> (bool, bool) {
        let (active, last) = self.slot_mut(event.detection);
        let was = *active;
        *active = event.active;
        if event.active || was {
            *last = Some(now);
        }
        (was != event.active, event.active && !was)
    }

    /// Abandonne les états actifs restés sans nouvelle ; vrai si modifié.
    pub fn expire(&mut self, now: DateTime<Utc>) -> bool {
        let mut changed = false;
        for d in [Detection::Motion, Detection::Person] {
            let (active, last) = self.slot_mut(d);
            if *active && last.is_none_or(|t| (now - t).num_seconds() > RESET_AFTER_SECONDS) {
                *active = false;
                changed = true;
            }
        }
        changed
    }
}

/// Événement de caméra pouvant déclencher un scénario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraEvent {
    Motion,
    Person,
    Offline,
    Online,
}

impl CameraEvent {
    pub fn label(self) -> &'static str {
        match self {
            Self::Motion => "Mouvement détecté",
            Self::Person => "Personne détectée",
            Self::Offline => "Caméra hors ligne",
            Self::Online => "Caméra de nouveau en ligne",
        }
    }

    /// Détection ONVIF nécessaire (mouvement, personne).
    pub fn detection(self) -> Option<Detection> {
        match self {
            Self::Motion => Some(Detection::Motion),
            Self::Person => Some(Detection::Person),
            Self::Offline | Self::Online => None,
        }
    }
}

impl From<Detection> for CameraEvent {
    fn from(d: Detection) -> Self {
        match d {
            Detection::Motion => Self::Motion,
            Detection::Person => Self::Person,
        }
    }
}

pub(super) fn publish_status(app: &AppState, camera_id: Uuid) {
    app.hub.publish(
        "camera_status",
        &serde_json::json!({ "camera_id": camera_id, "status": app.cameras.status(camera_id) }),
    );
}

/// Écoute établie : état, et journal si elle était en panne.
pub(super) fn listening_started(app: &AppState, cam: &CameraRow, source: &str) {
    let recovered = app.cameras.update_activity(cam.id, |a| {
        let recovered = a.error.is_some();
        a.listening = true;
        a.listening_since = Some(Utc::now());
        a.error = None;
        recovered
    });
    publish_status(app, cam.id);
    if recovered {
        app.events.emit(
            NewEvent::new(
                Category::Camera,
                Severity::Info,
                source,
                format!("Détection de la caméra « {} » rétablie", cam.name),
            )
            .camera(cam.id),
        );
    }
}

/// Début d'une détection : journal, scénarios et chronologie.
pub(super) fn detection_started(
    app: &AppState,
    cam: &CameraRow,
    detection: Detection,
    at: DateTime<Utc>,
    source: &str,
) {
    let kind = CameraEvent::from(detection);
    app.events.emit(
        NewEvent::new(
            Category::Camera,
            Severity::Info,
            source,
            format!("{} — « {} »", kind.label(), cam.name),
        )
        .camera(cam.id),
    );
    app.automation.notify_camera(cam.id, &cam.name, kind);
    crate::babyphone::camera_detection(app, cam, detection);
    tokio::spawn(timeline::record_start(app.clone(), cam.id, detection, at));
}

/// Client ONVIF d'une caméra, après contrôle de l'adresse par la politique réseau.
async fn connect(app: &AppState, cam: &CameraRow) -> Result<OnvifClient, String> {
    let target = parse_stream_url(&cam.stream_url)?;
    let port = u16::try_from(cam.onvif_port).map_err(|_| "port ONVIF invalide".to_string())?;
    let addrs = app.network.resolve_and_check(&target.host, port).await?;
    let creds = camera_credentials(app, cam.id)
        .await
        .map_err(|_| "identifiants de la caméra illisibles".to_string())?;
    OnvifClient::connect(&target.host, port, addrs[0], creds).await
}

/// Photo instantanée d'une caméra : service ONVIF, ou dernière image de
/// l'analyse du mouvement.
pub async fn snapshot(app: &AppState, camera_id: Uuid) -> Result<Vec<u8>, String> {
    let cam = get_camera(&app.db, camera_id)
        .await
        .map_err(|e| crate::storage::describe_db_error(&e))?
        .ok_or("caméra introuvable")?;
    if !cam.onvif_enabled {
        if cam.motion_detection {
            return motion::snapshot(app, camera_id).await;
        }
        return Err("ONVIF et détection de mouvement désactivés pour cette caméra".into());
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        connect(app, &cam).await?.snapshot().await
    })
    .await
    .map_err(|_| "la caméra n'a pas fourni de photo à temps".to_string())?
}

fn fingerprint(c: &CameraRow) -> String {
    format!("{}|{}|{}", c.stream_url, c.onvif_port, c.updated_at.timestamp_micros())
}

/// Caméra écoutée : ONVIF prioritaire, sinon analyse de l'image.
fn detects(c: &CameraRow) -> bool {
    c.enabled && (c.onvif_enabled || c.motion_detection)
}

/// Superviseur : une tâche d'écoute par caméra active dont la détection est
/// activée, relancée quand la caméra est modifiée.
pub async fn run_detection(app: AppState, shutdown: CancellationToken) {
    let mut listeners: HashMap<Uuid, (String, CancellationToken)> = HashMap::new();
    loop {
        match list_cameras(&app.db).await {
            Ok(cameras) => {
                let wanted: HashMap<Uuid, CameraRow> = cameras.into_iter().filter(detects).map(|c| (c.id, c)).collect();
                listeners.retain(|id, (print, token)| {
                    let keep = wanted.get(id).is_some_and(|c| fingerprint(c) == *print);
                    if !keep {
                        token.cancel();
                        app.cameras.clear_activity(*id);
                        publish_status(&app, *id);
                    }
                    keep
                });
                for (id, cam) in wanted {
                    if let Entry::Vacant(slot) = listeners.entry(id) {
                        let token = shutdown.child_token();
                        slot.insert((fingerprint(&cam), token.clone()));
                        app.cameras.update_activity(id, |_| ());
                        tokio::spawn(listen(app.clone(), cam, token));
                    }
                }
            }
            Err(e) => {
                tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "lecture des caméras impossible");
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = app.cameras.detection_reload.notified() => {}
            _ = shutdown.cancelled() => return,
        }
    }
}

async fn listen(app: AppState, cam: CameraRow, token: CancellationToken) {
    let source = if cam.onvif_enabled {
        ONVIF_SOURCE
    } else {
        motion::SOURCE
    };
    let mut failures: u32 = 0;
    loop {
        let result = if cam.onvif_enabled {
            session(&app, &cam, &token, &mut failures).await
        } else {
            motion::session(&app, &cam, &token, &mut failures).await
        };
        let error = match result {
            Ok(()) => return,
            Err(e) => e,
        };
        if token.is_cancelled() {
            return;
        }
        failures += 1;
        let first = app.cameras.update_activity(cam.id, |a| {
            let first = a.error.is_none();
            *a = CameraActivity {
                error: Some(error.clone()),
                last_motion_at: a.last_motion_at,
                last_person_at: a.last_person_at,
                ..CameraActivity::default()
            };
            first
        });
        publish_status(&app, cam.id);
        tokio::spawn(timeline::record_end(app.db.clone(), cam.id, None, Utc::now()));
        if first {
            app.events.emit(
                NewEvent::new(
                    Category::Camera,
                    Severity::Warning,
                    source,
                    format!("Détection de la caméra « {} » indisponible : {error}", cam.name),
                )
                .camera(cam.id),
            );
        }
        let delay = Duration::from_secs((10u64 << (failures - 1).min(5)).min(300));
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = token.cancelled() => return,
        }
    }
}

/// Abonnement puis interrogation continue ; `Ok` uniquement à l'arrêt demandé.
async fn session(app: &AppState, cam: &CameraRow, token: &CancellationToken, failures: &mut u32) -> Result<(), String> {
    let client = connect(app, cam).await?;
    let sub = client.create_pull_point().await?;
    if token.is_cancelled() {
        let _ = client.unsubscribe(&sub).await;
        return Ok(());
    }
    *failures = 0;
    listening_started(app, cam, ONVIF_SOURCE);
    tracing::info!(camera = %cam.name, "abonné aux événements ONVIF");

    let mut renewed = Instant::now();
    loop {
        let started = Instant::now();
        let events = tokio::select! {
            r = client.pull(&sub) => r?,
            _ = token.cancelled() => {
                let _ = client.unsubscribe(&sub).await;
                return Ok(());
            }
        };
        let now = Utc::now();
        for event in events {
            let (changed, began) = app.cameras.update_activity(cam.id, |a| a.apply(&event, now));
            if changed {
                publish_status(app, cam.id);
            }
            if began && !event.initial {
                detection_started(app, cam, event.detection, now, ONVIF_SOURCE);
            } else if changed && !event.active {
                tokio::spawn(timeline::record_end(app.db.clone(), cam.id, Some(event.detection), now));
            }
        }
        if app.cameras.update_activity(cam.id, |a| a.expire(now)) {
            publish_status(app, cam.id);
            let ended = app.cameras.activity(cam.id).map_or(vec![], |a| {
                [Detection::Motion, Detection::Person]
                    .into_iter()
                    .filter(|d| !a.state(*d).0)
                    .collect()
            });
            for d in ended {
                tokio::spawn(timeline::record_end(app.db.clone(), cam.id, Some(d), now));
            }
        }
        if renewed.elapsed() >= Duration::from_secs(60) {
            if let Err(e) = client.renew(&sub).await {
                tracing::debug!(camera = %cam.name, erreur = %e, "prolongation de l'abonnement ONVIF refusée");
            }
            renewed = Instant::now();
        }
        // Caméras qui répondent sans attendre : une interrogation par seconde.
        if let Some(rest) = Duration::from_secs(1).checked_sub(started.elapsed()) {
            tokio::select! {
                _ = tokio::time::sleep(rest) => {}
                _ = token.cancelled() => {
                    let _ = client.unsubscribe(&sub).await;
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(detection: Detection, active: bool, initial: bool) -> OnvifEvent {
        OnvifEvent {
            detection,
            active,
            initial,
        }
    }

    #[test]
    fn activity_tracks_starts_and_ends() {
        let t0 = Utc::now();
        let mut a = CameraActivity::default();
        assert_eq!(a.apply(&ev(Detection::Motion, true, false), t0), (true, true));
        assert_eq!(a.apply(&ev(Detection::Motion, true, false), t0), (false, false));
        assert!(a.motion && !a.person);
        let t1 = t0 + chrono::Duration::seconds(20);
        assert_eq!(a.apply(&ev(Detection::Motion, false, false), t1), (true, false));
        assert_eq!(a.last_motion_at, Some(t1));
        // Fin d'une activité jamais vue : rien à signaler.
        assert_eq!(a.apply(&ev(Detection::Person, false, true), t1), (false, false));
        assert_eq!(a.last_person_at, None);
    }

    #[test]
    fn stuck_activity_is_reset() {
        let t0 = Utc::now();
        let mut a = CameraActivity::default();
        a.apply(&ev(Detection::Person, true, false), t0);
        assert!(!a.expire(t0 + chrono::Duration::seconds(60)));
        assert!(a.expire(t0 + chrono::Duration::seconds(RESET_AFTER_SECONDS + 1)));
        assert!(!a.person);
    }

    #[test]
    fn recent_activity_requires_enough_observation() {
        let now = Utc::now();
        let mut a = CameraActivity::default();
        assert!(a.recent(Detection::Motion, 10, now).is_err());
        a.listening = true;
        a.listening_since = Some(now - chrono::Duration::minutes(5));
        // Aucune activité, mais écoute plus courte que la fenêtre : indéterminé.
        assert!(a.recent(Detection::Motion, 10, now).is_err());
        assert_eq!(a.recent(Detection::Motion, 3, now), Ok(false));
        a.last_motion_at = Some(now - chrono::Duration::minutes(2));
        assert_eq!(a.recent(Detection::Motion, 3, now), Ok(true));
        a.motion = true;
        a.last_motion_at = Some(now - chrono::Duration::minutes(8));
        assert_eq!(a.recent(Detection::Motion, 3, now), Ok(true));
        assert_eq!(a.recent(Detection::Person, 3, now), Ok(false));
    }
}
