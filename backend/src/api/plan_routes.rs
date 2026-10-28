use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::{Admin, Viewer},
    error::{ApiJson, ApiPath, AppError, AppResult},
    floor_plans::{self, FloorPlan, PlanInput},
    state::AppState,
};

fn changed(state: &AppState) {
    state.hub.publish("config_changed", &json!({ "entity": "floor_plans" }));
}

pub async fn list(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<FloorPlan>>> {
    Ok(Json(floor_plans::list(&state.db).await?))
}

pub async fn create(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiJson(input): ApiJson<PlanInput>,
) -> AppResult<(StatusCode, Json<FloorPlan>)> {
    let plan = floor_plans::create(&state.db, input).await?;
    changed(&state);
    Ok((StatusCode::CREATED, Json(plan)))
}

pub async fn update(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<PlanInput>,
) -> AppResult<Json<FloorPlan>> {
    let plan = floor_plans::update(&state.db, id, input).await?;
    changed(&state);
    Ok(Json(plan))
}

pub async fn delete(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    floor_plans::delete(&state.db, id).await?;
    changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn image(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Response> {
    let (content_type, bytes) = floor_plans::image(&state.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("image du plan"))?;
    Ok(([(header::CONTENT_TYPE, content_type)], bytes).into_response())
}

/// Corps brut de la requête : l'image (PNG, JPEG ou WebP).
pub async fn upload_image(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
    body: Bytes,
) -> AppResult<Json<FloorPlan>> {
    let plan = floor_plans::set_image(&state.db, id, &body).await?;
    changed(&state);
    Ok(Json(plan))
}
