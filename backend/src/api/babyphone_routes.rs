//! Babyphone (voir [`crate::babyphone`]) : état et journal pour tout lecteur
//! (invité du mode kiosque compris), armement de la surveillance par tout
//! compte connecté, lecteurs compris.

use axum::{Json, extract::State};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    auth::{Authenticated, Viewer},
    babyphone::{self, BabyphoneStatus},
    error::{ApiJson, ApiQuery, AppResult},
    events::EventRecord,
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
