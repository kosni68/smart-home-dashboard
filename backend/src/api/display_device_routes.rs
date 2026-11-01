//! Personnalisation des appareils d'affichage (voir
//! [`crate::display_devices`]) : lecture par l'appareil lui-même (invité du
//! mode kiosque compris), enregistrement par tout compte connecté, lecteurs
//! compris, et suppression par les administrateurs.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{Admin, Authenticated, Viewer},
    display_devices::{self, DisplayDevice, DisplayDeviceInput, DisplayDeviceSummary},
    error::{ApiJson, ApiPath, ApiQuery, AppResult},
    state::AppState,
};

pub async fn list(
    State(state): State<AppState>,
    Authenticated(_): Authenticated,
) -> AppResult<Json<Vec<DisplayDeviceSummary>>> {
    Ok(Json(display_devices::list(&state.db).await?))
}

#[derive(Debug, Deserialize)]
pub struct GetQuery {
    /// Lecture par l'appareil lui-même, à l'ouverture de l'interface.
    #[serde(default)]
    seen: bool,
}

pub async fn get(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<GetQuery>,
) -> AppResult<Json<DisplayDevice>> {
    Ok(Json(display_devices::get(&state.db, id, q.seen).await?))
}

pub async fn save(
    State(state): State<AppState>,
    headers: HeaderMap,
    Authenticated(_): Authenticated,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<DisplayDeviceInput>,
) -> AppResult<Json<DisplayDevice>> {
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    Ok(Json(display_devices::save(&state.db, id, input, user_agent).await?))
}

pub async fn delete(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    display_devices::delete(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
