//! Babyphone (voir [`crate::babyphone`]) : état et journal pour tout lecteur
//! (invité du mode kiosque compris), armement de la surveillance et
//! enregistrement manuel de la caméra de la chambre par tout compte connecté,
//! lecteurs compris ; réglages de la caméra Shelly de la chambre (vision de
//! nuit, sensibilité du mouvement) par les administrateurs.

use axum::{Json, extract::State, http::StatusCode};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    auth::{Admin, Authenticated, Viewer},
    babyphone::{self, BabyphoneStatus},
    cameras::{
        recording::{self, RecordingRow},
        shelly::{self, CameraTuning, CameraTuningView},
    },
    error::{ApiJson, ApiQuery, AppError, AppResult},
    events::{Category, EventRecord, NewEvent, Severity},
    state::AppState,
};

#[derive(Debug, Serialize)]
pub struct BabyphoneResponse {
    #[serde(flatten)]
    pub status: BabyphoneStatus,
    /// Événements du babyphone (pleurs, mouvements, température), du plus récent au plus ancien.
    pub journal: Vec<EventRecord>,
}

fn default_hours() -> u32 {
    24
}

#[derive(Debug, Deserialize)]
pub struct JournalQuery {
    #[serde(default = "default_hours")]
    hours: u32,
}

pub async fn get(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<JournalQuery>,
) -> AppResult<Json<BabyphoneResponse>> {
    let status = babyphone::status(&state);
    let journal = if status.enabled {
        let since = Utc::now() - Duration::hours(i64::from(q.hours.clamp(1, 168)));
        babyphone::journal(&state.db, since).await?
    } else {
        Vec::new()
    };
    Ok(Json(BabyphoneResponse { status, journal }))
}

#[derive(Debug, Deserialize)]
pub struct ArmInput {
    pub armed: bool,
}

pub async fn set_armed(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiJson(input): ApiJson<ArmInput>,
) -> AppResult<Json<BabyphoneStatus>> {
    Ok(Json(
        babyphone::set_armed(&state, input.armed, &format!("user:{}", user.username)).await?,
    ))
}

/// Caméra de la chambre : module affiché et caméra choisie.
fn room_camera(state: &AppState) -> AppResult<Uuid> {
    let s = state.settings.get().babyphone;
    if !s.enabled {
        return Err(AppError::Conflict(
            "babyphone masqué (Configuration › Babyphone)".into(),
        ));
    }
    s.camera_id
        .ok_or_else(|| AppError::Conflict("aucune caméra choisie pour le babyphone (Configuration › Babyphone)".into()))
}

#[derive(Debug, Deserialize)]
pub struct RecordInput {
    /// Durée demandée (durée par défaut des enregistrements sinon), bornée.
    #[serde(default)]
    pub seconds: Option<u32>,
}

/// Démarre (ou prolonge) l'enregistrement de la caméra de la chambre. Mêmes
/// conditions que depuis la page Caméras (enregistrement activé, passerelle,
/// caméra active), mais ouvert à tout compte connecté.
pub async fn start_recording(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiJson(input): ApiJson<RecordInput>,
) -> AppResult<(StatusCode, Json<RecordingRow>)> {
    let camera_id = room_camera(&state)?;
    let name = state.settings.get().babyphone.name;
    let reason = format!("{name} : enregistrement manuel par {}", user.username);
    let row = recording::start(&state, camera_id, input.seconds, &reason, babyphone::SOURCE).await?;
    Ok((StatusCode::ACCEPTED, Json(row)))
}

/// Arrête l'enregistrement en cours de la caméra de la chambre.
pub async fn stop_recording(State(state): State<AppState>, Authenticated(_): Authenticated) -> AppResult<StatusCode> {
    let camera_id = room_camera(&state)?;
    recording::stop(&state, camera_id)?;
    Ok(StatusCode::ACCEPTED)
}

/// Préfixe MQTT enregistré de la caméra Shelly du babyphone.
fn camera_prefix(state: &AppState) -> AppResult<String> {
    state
        .settings
        .get()
        .babyphone
        .camera_prefix()
        .map(str::to_string)
        .ok_or_else(|| {
            AppError::Conflict(
                "aucune caméra Shelly : renseignez et enregistrez son préfixe MQTT dans les réglages du babyphone"
                    .into(),
            )
        })
}

/// Réglages actuels de la caméra Shelly, lus en RPC MQTT.
pub async fn get_camera_settings(State(state): State<AppState>, Admin(_): Admin) -> AppResult<Json<CameraTuningView>> {
    let prefix = camera_prefix(&state)?;
    Ok(Json(shelly::read(&state, &prefix).await?))
}

/// Modifie les réglages de la caméra Shelly (champs absents : inchangés).
pub async fn set_camera_settings(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(changes): ApiJson<CameraTuning>,
) -> AppResult<Json<CameraTuningView>> {
    if !state.settings.get().security.device_commands_enabled {
        return Err(AppError::Forbidden(
            "l'envoi de commandes MQTT est désactivé (Configuration > Sécurité)".into(),
        ));
    }
    let prefix = camera_prefix(&state)?;
    let (view, changed) = shelly::apply(&state, &prefix, &changes).await?;
    if !changed.is_empty() {
        let restart = if view.restart_required {
            " (redémarrage de la caméra nécessaire)"
        } else {
            ""
        };
        state.events.emit(NewEvent::new(
            Category::Config,
            Severity::Info,
            format!("user:{}", user.username),
            format!(
                "Réglages de la caméra Shelly « {prefix} » modifiés : {}{restart}",
                changed.join(", ")
            ),
        ));
    }
    Ok(Json(view))
}
