//! API HTTP (REST + WebSocket).
//!
//! Conventions : toutes les routes métier sont sous `/api`, les réponses sont
//! en JSON, les erreurs suivent le format décrit dans [`crate::error`].
//! Lecture : rôle `viewer` (ou invité en mode kiosque) ; modification et
//! commandes : rôle `admin`. Les routes `/api/bridge/*` sont réservées au pont
//! Matter (jeton `MATTER_BRIDGE_TOKEN`, voir [`crate::matter`]), les routes
//! `/api/internal/*` à la passerelle vidéo (identifiants de son API), les
//! routes `/api/location/report` et `/api/location/me` aux téléphones suivis
//! (jeton propre à chaque téléphone, voir [`crate::location`]).

mod allergy_routes;
mod auth_routes;
mod babyphone_routes;
mod climate_routes;
mod config_routes;
mod data_routes;
mod discovery_routes;
mod display_device_routes;
mod explorer_routes;
mod internal_routes;
mod location_routes;
mod matter_routes;
mod network_routes;
mod plan_routes;
mod transfer_routes;
mod web_push_routes;
mod ws;

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use serde_json::json;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use crate::{auth, error::AppError, state::AppState};

/// Taille maximale des corps de requête.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Taille maximale d'un envoi d'image (plans de la maison).
pub const MAX_UPLOAD_BYTES: usize = crate::floor_plans::MAX_IMAGE_BYTES + 64 * 1024;
/// Taille maximale d'un fichier de configuration importé (images des plans comprises).
pub const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        // Authentification et comptes
        .route("/auth/login", post(auth_routes::login))
        .route("/auth/login/totp", post(auth_routes::login_totp))
        .route("/auth/totp", get(auth_routes::totp_status))
        .route("/auth/totp/setup", post(auth_routes::totp_setup))
        .route("/auth/totp/enable", post(auth_routes::totp_enable))
        .route("/auth/totp/disable", post(auth_routes::totp_disable))
        .route("/auth/totp/recovery-codes", post(auth_routes::totp_recovery_codes))
        .route("/auth/logout", post(auth_routes::logout))
        .route("/auth/me", get(auth_routes::me))
        .route("/auth/media", get(auth_routes::media_check))
        .route("/auth/password", post(auth_routes::change_password))
        .route("/users", get(auth_routes::list_users).post(auth_routes::create_user))
        .route(
            "/users/{id}",
            put(auth_routes::update_user).delete(auth_routes::delete_user),
        )
        .route("/users/{id}/revoke-sessions", post(auth_routes::revoke_sessions))
        .route("/users/{id}/reset-totp", post(auth_routes::reset_totp))
        // Données
        .route("/system/info", get(data_routes::system_info))
        .route("/system/health", get(data_routes::system_health))
        .route("/overview", get(data_routes::overview))
        .route("/house", get(data_routes::house_mode).put(data_routes::set_house_mode))
        .route("/babyphone", get(babyphone_routes::get))
        .route("/babyphone/armed", put(babyphone_routes::set_armed))
        .route(
            "/babyphone/record",
            post(babyphone_routes::start_recording).delete(babyphone_routes::stop_recording),
        )
        .route(
            "/babyphone/camera-settings",
            get(babyphone_routes::get_camera_settings).put(babyphone_routes::set_camera_settings),
        )
        .route("/sensors", get(data_routes::sensors))
        .route("/measurements/kinds", get(data_routes::kinds))
        .route("/measurements/sources", get(data_routes::measurement_sources))
        .route("/measurements/history", get(data_routes::history))
        .route("/measurements/extremes", get(data_routes::extremes))
        .route("/comfort", get(data_routes::comfort_report))
        .route("/comfort/insights", get(data_routes::comfort_insights))
        .route("/recordings", get(data_routes::recordings))
        .route("/recordings/{id}", delete(config_routes::delete_recording))
        .route("/recordings/{id}/video", get(data_routes::recording_video))
        .route("/cameras/timeline", get(data_routes::camera_timeline))
        .route("/cameras/favorites", get(data_routes::camera_favorites))
        .route(
            "/cameras/detections/favorite",
            put(data_routes::set_detections_favorite),
        )
        .route("/cameras/detections/delete", post(config_routes::delete_detections))
        .route("/cameras/detections/{id}", delete(config_routes::delete_detection))
        .route(
            "/cameras/detections/{id}/favorite",
            put(data_routes::set_detection_favorite),
        )
        .route(
            "/cameras/detections/{id}/snapshot",
            get(data_routes::detection_snapshot),
        )
        .route("/events", get(data_routes::events))
        .route("/alerts", get(data_routes::alerts))
        .route("/alerts/{id}/ack", post(data_routes::ack_alert))
        .route("/weather", get(data_routes::weather))
        .route("/weather/refresh", post(data_routes::weather_refresh))
        .route("/weather/geocode", get(data_routes::geocode))
        .route("/allergies", get(allergy_routes::list))
        .route(
            "/allergies/{day}",
            put(allergy_routes::upsert).delete(allergy_routes::delete),
        )
        .route("/energy/summary", get(data_routes::energy_summary))
        .route("/energy/history", get(data_routes::energy_history))
        .route("/shutters", get(data_routes::shutters))
        .route("/shutters/commands", post(data_routes::send_shutter_group_command))
        .route("/switches", get(data_routes::switches))
        .route("/gates", get(data_routes::gates))
        .route("/climates", get(climate_routes::list))
        .route("/devices/{id}/climate", post(climate_routes::send))
        .route(
            "/devices/{id}/commands",
            get(data_routes::device_commands).post(data_routes::send_command),
        )
        // Configuration
        .route(
            "/rooms",
            get(config_routes::list_rooms).post(config_routes::create_room),
        )
        .route(
            "/rooms/{id}",
            put(config_routes::update_room).delete(config_routes::delete_room),
        )
        .route(
            "/devices",
            get(config_routes::list_devices).post(config_routes::create_device),
        )
        .route(
            "/devices/{id}",
            get(config_routes::get_device)
                .put(config_routes::update_device)
                .delete(config_routes::delete_device),
        )
        .route(
            "/devices/{id}/bindings",
            get(config_routes::list_bindings).post(config_routes::create_binding),
        )
        .route("/shelly/probe", post(config_routes::probe_shelly))
        .route("/bindings", get(config_routes::all_bindings))
        .route("/bindings/preview", post(config_routes::preview_decoder))
        .route(
            "/bindings/{id}",
            put(config_routes::update_binding).delete(config_routes::delete_binding),
        )
        .route(
            "/cameras",
            get(config_routes::list_cameras).post(config_routes::create_camera),
        )
        .route(
            "/cameras/{id}",
            put(config_routes::update_camera).delete(config_routes::delete_camera),
        )
        .route("/cameras/{id}/test", post(config_routes::test_camera))
        .route(
            "/cameras/{id}/record",
            post(config_routes::start_recording).delete(config_routes::stop_recording),
        )
        .route(
            "/notifications/push-token",
            put(config_routes::set_push_token).delete(config_routes::clear_push_token),
        )
        .route("/notifications/test", post(config_routes::test_push))
        .route("/notifications/web-push", get(web_push_routes::info))
        .route(
            "/notifications/web-push/subscriptions",
            post(web_push_routes::subscribe),
        )
        .route(
            "/notifications/web-push/subscriptions/{id}",
            delete(web_push_routes::unsubscribe),
        )
        .route("/notifications/web-push/test", post(web_push_routes::test))
        .route("/settings", get(config_routes::get_settings))
        .route("/settings/{section}", put(config_routes::put_settings))
        // Personnalisation de chaque appareil d'affichage
        .route("/display-devices", get(display_device_routes::list))
        .route(
            "/display-devices/{id}",
            get(display_device_routes::get)
                .put(display_device_routes::save)
                .delete(display_device_routes::delete),
        )
        .route("/mqtt/status", get(config_routes::mqtt_status))
        .route(
            "/mqtt/password",
            put(config_routes::set_mqtt_password).delete(config_routes::clear_mqtt_password),
        )
        .route("/mqtt/test", post(config_routes::test_mqtt))
        .route("/mqtt/broker/accounts", get(config_routes::list_broker_accounts))
        .route(
            "/mqtt/broker/accounts/{username}",
            put(config_routes::put_broker_account).delete(config_routes::delete_broker_account),
        )
        .route("/discovery", get(discovery_routes::list))
        .route("/discovery/scan", post(discovery_routes::scan))
        .route("/discovery/{key}/adopt", post(discovery_routes::adopt))
        .route("/discovery/{key}/ignored", put(discovery_routes::set_ignored))
        .route(
            "/network/scan",
            get(network_routes::status)
                .post(network_routes::start)
                .delete(network_routes::cancel),
        )
        .route(
            "/mqtt/diagnostics",
            get(config_routes::mqtt_diagnostics).delete(config_routes::clear_mqtt_diagnostics),
        )
        .route("/mqtt/explorer/topics", get(explorer_routes::topics))
        .route("/mqtt/explorer/topic", get(explorer_routes::topic))
        .route("/mqtt/explorer/listen", put(explorer_routes::listen))
        .route("/mqtt/publish", post(explorer_routes::publish))
        .route(
            "/alert-rules",
            get(config_routes::list_alert_rules).post(config_routes::create_alert_rule),
        )
        .route(
            "/alert-rules/{id}",
            put(config_routes::update_alert_rule).delete(config_routes::delete_alert_rule),
        )
        .route(
            "/automations",
            get(config_routes::list_automations).post(config_routes::create_automation),
        )
        .route("/automations/validate", post(config_routes::validate_automation))
        .route("/automations/runs", get(config_routes::automation_runs))
        .route(
            "/automations/emergency-stop",
            get(config_routes::get_emergency_stop).put(config_routes::set_emergency_stop),
        )
        .route(
            "/automations/{id}",
            put(config_routes::update_automation).delete(config_routes::delete_automation),
        )
        .route("/automations/{id}/enabled", put(config_routes::set_automation_enabled))
        .route("/config/export", post(transfer_routes::export))
        // Pont Matter (jeton du pont) et son état (administrateurs)
        .route("/matter", get(matter_routes::status))
        .route("/bridge/snapshot", get(matter_routes::snapshot))
        .route("/bridge/devices/{id}/commands", post(matter_routes::send_command))
        .route("/bridge/house", put(matter_routes::set_house_mode))
        .route("/bridge/status", put(matter_routes::report))
        .route("/bridge/events", get(matter_routes::events))
        // Passerelle vidéo : crochet du pré-enregistrement.
        .route("/internal/recording-segments", get(internal_routes::recording_segment))
        // Suivi de position des téléphones (envois de l'application par jeton)
        .route("/location/report", post(location_routes::report))
        .route("/location/me", get(location_routes::me))
        .route(
            "/location/trackers",
            get(location_routes::list).post(location_routes::create),
        )
        .route(
            "/location/trackers/{id}",
            put(location_routes::update).delete(location_routes::delete),
        )
        .route("/location/trackers/{id}/points", get(location_routes::track))
        .route("/location/trackers/{id}/token", post(location_routes::renew_token))
        .route("/floor-plans", get(plan_routes::list).post(plan_routes::create))
        .route(
            "/floor-plans/{id}",
            put(plan_routes::update).delete(plan_routes::delete),
        )
        .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES));

    // Images des plans : seule route acceptant un corps volumineux.
    let uploads = Router::new()
        .route(
            "/floor-plans/{id}/image",
            get(plan_routes::image).put(plan_routes::upload_image),
        )
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES))
        .layer(RequestBodyLimitLayer::new(MAX_UPLOAD_BYTES));

    // Import d'une configuration : le fichier contient les images des plans.
    let imports = Router::new()
        .route("/config/import", post(transfer_routes::import))
        .layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES))
        .layer(RequestBodyLimitLayer::new(MAX_IMPORT_BYTES));

    let api = api
        .merge(uploads)
        .merge(imports)
        .fallback(api_not_found)
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(30),
        ));

    let mut app = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/ws", get(ws::handler))
        .nest("/api", api)
        .layer(middleware::from_fn_with_state(state.clone(), auth::origin_guard))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("referrer-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(TraceLayer::new_for_http());

    // CORS désactivé par défaut (frontend servi sur la même origine).
    let origins: Vec<HeaderValue> = state
        .config
        .cors_allowed_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    if !origins.is_empty() {
        app = app.layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_credentials(true)
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                .allow_headers([header::CONTENT_TYPE]),
        );
    }
    app.with_state(state)
}

/// Processus vivant (healthcheck Docker) : aucune information sensible.
async fn health() -> impl IntoResponse {
    Json(json!({ "status": "ok" }))
}

/// Dépendances indispensables disponibles (base de données).
async fn ready(State(state): State<AppState>) -> Response {
    match crate::storage::ping(&state.db).await {
        Ok(_) => Json(json!({ "status": "ready", "checks": { "database": "ok" } })).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "not_ready", "checks": { "database": "error" } })),
        )
            .into_response(),
    }
}

async fn api_not_found() -> AppError {
    AppError::NotFound("route inconnue".into())
}
