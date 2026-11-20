//! Babyphone (voir [`crate::babyphone`]) : état et journal pour tout lecteur
//! (invité du mode kiosque compris), armement de la surveillance par tout
//! compte connecté, lecteurs compris ; réglages de la caméra Shelly de la
//! chambre (vision de nuit, sensibilité du mouvement) par les administrateurs.

use axum::{Json, extract::State};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    auth::{Admin, Authenticated, Viewer},
    babyphone::{self, BabyphoneStatus},
    cameras::shelly::{self, CameraTuning, CameraTuningView},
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
