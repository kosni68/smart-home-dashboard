//! Climatiseurs (modules Faikin) : état rapporté et envoi de réglages.

use axum::{Json, extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    auth::{Admin, Viewer},
    devices::{
        self, CommandRecord,
        climate::{self, ClimateConfig, ClimateSettings, ClimateState},
    },
    error::{ApiJson, ApiPath, AppResult},
    state::AppState,
};

/// Silence au-delà duquel l'état affiché est signalé comme ancien (le module
/// publie un relevé chaque minute par défaut).
const STALE_AFTER_SECONDS: i64 = 5 * 60;

#[derive(Debug, Serialize)]
pub struct ClimateView {
    pub id: Uuid,
    pub name: String,
    pub room_id: Option<Uuid>,
    pub enabled: bool,
    pub configured: bool,
    pub has_feedback: bool,
    pub missing: Vec<String>,
    pub min_temperature: f64,
    pub max_temperature: f64,
    pub temperature_step: f64,
    pub record_measurements: bool,
    pub state: Option<ClimateState>,
    /// Dernier message reçu du module.
    pub reported_at: Option<DateTime<Utc>>,
    /// Aucun message depuis plusieurs minutes.
    pub stale: bool,
    pub last_command: Option<CommandRecord>,
    pub pending_command: Option<Uuid>,
}

pub async fn list(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<ClimateView>>> {
    let rows = devices::list_devices(&state.db, None, Some(climate::KIND)).await?;
    let now = Utc::now();
    let mut out = Vec::with_capacity(rows.len());
    for d in rows {
        let cfg: ClimateConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
        let missing = climate::missing(&cfg);
        let view = state.climate.state_of(d.id);
        out.push(ClimateView {
            id: d.id,
            name: d.name,
            room_id: d.room_id,
            enabled: d.enabled,
            configured: missing.is_empty(),
            has_feedback: climate::has_feedback(&cfg),
            missing,
            min_temperature: cfg.min_temperature,
            max_temperature: cfg.max_temperature,
            temperature_step: cfg.temperature_step,
            record_measurements: cfg.record_measurements,
            stale: view
                .as_ref()
                .is_some_and(|v| (now - v.reported_at).num_seconds() > STALE_AFTER_SECONDS),
            reported_at: view.as_ref().map(|v| v.reported_at),
            state: view.map(|v| v.state),
            last_command: devices::last_command(&state.db, d.id).await?,
            pending_command: state.climate.pending_command(d.id),
        });
    }
    Ok(Json(out))
}

pub async fn send(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(settings): ApiJson<ClimateSettings>,
) -> AppResult<(StatusCode, Json<CommandRecord>)> {
    let record = state
        .climate
        .send(&state, id, settings, &format!("user:{}", user.username))
        .await?;
    Ok((StatusCode::ACCEPTED, Json(record)))
}
