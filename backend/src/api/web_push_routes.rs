//! Notifications Web Push : abonnement de l'appareil (navigateur ou
//! application installée), liste des appareils du compte et envoi de test.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    alerts::{Notification, NotificationKind},
    auth::Authenticated,
    error::{ApiJson, ApiPath, AppError, AppResult},
    events::Severity,
    state::AppState,
    webpush::{self, SubscriptionInput, SubscriptionView},
};

/// Clé publique VAPID (`applicationServerKey`) et appareils du compte.
pub async fn info(State(state): State<AppState>, Authenticated(user): Authenticated) -> AppResult<Json<Value>> {
    let keys = webpush::vapid_keys(&state).await?;
    Ok(Json(json!({
        "public_key": keys.public_key,
        "enabled": state.settings.get().notifications.web_push.enabled,
        "subscriptions": webpush::list_for_user(&state.db, user.id).await?,
    })))
}

pub async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Authenticated(user): Authenticated,
    ApiJson(input): ApiJson<SubscriptionInput>,
) -> AppResult<(StatusCode, Json<SubscriptionView>)> {
    let valid = webpush::validate_subscription(&input).map_err(AppError::Validation)?;
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let view = webpush::subscribe(&state.db, user.id, &valid, user_agent).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    webpush::unsubscribe(&state.db, id, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Envoie une notification de test aux appareils du compte connecté.
pub async fn test(State(state): State<AppState>, Authenticated(user): Authenticated) -> AppResult<Json<Value>> {
    let notification = Notification {
        kind: NotificationKind::Alert,
        title: "Test de notification".into(),
        message: format!("Notification de test envoyée à vos appareils ({}).", user.username),
        severity: Severity::Info,
        alert_id: None,
        ts: chrono::Utc::now(),
        image: None,
    };
    let report = webpush::broadcast(&state, &notification, Some(user.id)).await?;
    let expired = if report.expired > 0 {
        format!(" {} abonnement(s) expiré(s) supprimé(s).", report.expired)
    } else {
        String::new()
    };
    Ok(Json(if report.devices() == 0 {
        json!({ "ok": false, "message": "Aucun appareil abonné : activez d'abord les notifications sur cet appareil." })
    } else if report.errors.is_empty() && report.delivered > 0 {
        json!({ "ok": true, "message": format!("Notification envoyée à {} appareil(s).{expired}", report.delivered) })
    } else if report.errors.is_empty() {
        json!({ "ok": false, "message": format!("Aucun appareil joignable.{expired}") })
    } else {
        json!({ "ok": false, "message": format!("Échec : {}.{expired}", report.errors.join(" ; ")) })
    }))
}
