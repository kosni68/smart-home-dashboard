//! Suivi de position des téléphones (voir [`crate::location`]) : envois de
//! l'application par jeton (`/location/report`, `/location/me`), lecture par
//! tout compte connecté (jamais par l'invité du mode kiosque), gestion des
//! téléphones par les administrateurs.

use axum::{Json, extract::State, http::StatusCode};
use chrono::Utc;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::{Admin, Authenticated},
    automation::{self, WatchedZone},
    error::{ApiJson, ApiPath, ApiQuery, AppResult},
    events::Category,
    location::{
        self, NewTracker, Report, ReportOutcome, Setup, TokenRequest, Track, TrackQuery, Tracker, TrackerAuth,
        TrackerCreated, TrackerUpdate,
    },
    state::AppState,
};

fn changed(state: &AppState) {
    state
        .hub
        .publish("config_changed", &json!({ "entity": "location_trackers" }));
}

pub async fn list(State(state): State<AppState>, Authenticated(_): Authenticated) -> AppResult<Json<Vec<Tracker>>> {
    Ok(Json(location::list(&state.db).await?))
}

pub async fn track(
    State(state): State<AppState>,
    Authenticated(_): Authenticated,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<TrackQuery>,
) -> AppResult<Json<Track>> {
    Ok(Json(location::track(&state.db, id, q, Utc::now()).await?))
}

pub async fn create(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<NewTracker>,
) -> AppResult<(StatusCode, Json<TrackerCreated>)> {
    let created = location::create(&state.db, input).await?;
    state.events.info(
        Category::Security,
        "location",
        format!(
            "Téléphone « {} » ajouté au suivi de position par « {} »",
            created.tracker.name, user.username
        ),
    );
    changed(&state);
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<TrackerUpdate>,
) -> AppResult<Json<Tracker>> {
    let tracker = location::update(&state.db, id, input).await?;
    changed(&state);
    Ok(Json(tracker))
}

pub async fn renew_token(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<TokenRequest>,
) -> AppResult<Json<Setup>> {
    let (tracker, setup) = location::renew_token(&state.db, id, input).await?;
    state.events.info(
        Category::Security,
        "location",
        format!(
            "Nouveau jeton pour le téléphone « {} » (l'ancien est refusé), par « {} »",
            tracker.name, user.username
        ),
    );
    Ok(Json(setup))
}

pub async fn delete(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    let name = location::delete(&state.db, id).await?;
    state.events.info(
        Category::Security,
        "location",
        format!(
            "Téléphone « {name} » retiré du suivi de position, historique effacé, par « {} »",
            user.username
        ),
    );
    changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    #[serde(flatten)]
    pub tracker: TrackerAuth,
    /// Zones des scénarios du téléphone, absentes si elles n'ont pas pu être lues.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zones: Option<Vec<WatchedZone>>,
}

/// Vérification de la configuration depuis l'application.
pub async fn me(State(state): State<AppState>, tracker: TrackerAuth) -> Json<MeResponse> {
    let zones = automation::tracker_zones(&state, tracker.id).await;
    Json(MeResponse { tracker, zones })
}

#[derive(Debug, Serialize)]
pub struct ReportResponse {
    #[serde(flatten)]
    pub outcome: ReportOutcome,
    pub tracker: TrackerAuth,
    /// Zones à surveiller : l'application relève plus souvent à leur approche.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zones: Option<Vec<WatchedZone>>,
}

pub async fn report(
    State(state): State<AppState>,
    tracker: TrackerAuth,
    ApiJson(report): ApiJson<Report>,
) -> AppResult<Json<ReportResponse>> {
    let retention_days = state.settings.get().retention.location_points_days;
    let (outcome, latest) = location::record(&state.db, &tracker, report, retention_days, Utc::now()).await?;
    if let Some(point) = latest {
        state
            .hub
            .publish("location", &json!({ "tracker_id": tracker.id, "point": point }));
        // Arrivée dans une zone ou départ : scénarios de géolocalisation.
        state.automation.notify_location(tracker.id, &tracker.name, point);
    }
    let zones = automation::tracker_zones(&state, tracker.id).await;
    Ok(Json(ReportResponse {
        outcome,
        tracker,
        zones,
    }))
}
