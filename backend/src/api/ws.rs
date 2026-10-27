//! Canal temps réel. Authentification par le cookie de session (même
//! origine), contrôle de l'en-tête `Origin` contre le détournement
//! inter-sites, revalidation périodique de la session.

use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use crate::{
    auth::{AuthUser, Viewer, origin_allowed},
    error::AppError,
    state::AppState,
};

pub async fn handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Viewer(user): Viewer,
    headers: HeaderMap,
) -> Response {
    if !origin_allowed(&headers, &state.config) {
        return AppError::Forbidden("origine WebSocket non autorisée".into()).into_response();
    }
    ws.max_message_size(16 * 1024)
        .on_upgrade(move |socket| session(socket, state, user))
}

async fn session_still_valid(state: &AppState, user: &AuthUser) -> bool {
    match user.session_id {
        None => state.settings.get().security.anonymous_read,
        Some(id) => sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = $1 AND s.expires_at > now() AND u.enabled)",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await
        .unwrap_or(true),
    }
}

async fn session(socket: WebSocket, state: AppState, user: AuthUser) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.hub.subscribe();
    let hello = json!({
        "type": "hello",
        "data": { "version": crate::VERSION, "server_time": Utc::now(), "user": user.username, "role": user.role }
    });
    if sender.send(Message::Text(hello.to_string().into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    let mut revalidate = tokio::time::interval(Duration::from_secs(300));
    revalidate.tick().await;
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(text) => {
                    if sender.send(Message::Text(text.as_ref().into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    let lagged = json!({ "type": "lagged", "data": { "skipped": skipped } });
                    if sender.send(Message::Text(lagged.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
            incoming = receiver.next() => match incoming {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if sender.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            _ = revalidate.tick() => {
                if !session_still_valid(&state, &user).await {
                    let _ = sender.send(Message::Close(None)).await;
                    break;
                }
            }
            _ = state.shutdown.cancelled() => {
                let _ = sender.send(Message::Close(None)).await;
                break;
            }
        }
    }
}
