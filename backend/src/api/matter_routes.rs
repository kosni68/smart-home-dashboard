//! Pont Matter : routes réservées au pont (`/api/bridge/*`, jeton partagé)
//! et état du pont pour l'interface (administrateurs).

use std::time::Duration;

use axum::{
    Json,
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::data_routes::{CommandInput, HouseModeInput};
use crate::{
    auth::Admin,
    devices::CommandRecord,
    error::{ApiJson, ApiPath, AppError, AppResult},
    house::{self, HouseState},
    matter::{self, Bridge, BridgeReport, BridgeSnapshot, MatterStatus},
    state::AppState,
};

pub async fn status(State(state): State<AppState>, Admin(_): Admin) -> Json<MatterStatus> {
    Json(state.matter.status(&state))
}

pub async fn snapshot(State(state): State<AppState>, _: Bridge) -> AppResult<Json<BridgeSnapshot>> {
    Ok(Json(matter::snapshot(&state).await?))
}

pub async fn send_command(
    State(state): State<AppState>,
    _: Bridge,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<CommandInput>,
) -> AppResult<(StatusCode, Json<CommandRecord>)> {
    matter::ensure_exposed(&state, id)?;
    let record = state
        .devices
        .send_command(&state, id, input.command, input.value, matter::SOURCE)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(record)))
}

pub async fn set_house_mode(
    State(state): State<AppState>,
    _: Bridge,
    ApiJson(input): ApiJson<HouseModeInput>,
) -> AppResult<Json<HouseState>> {
    if !state.settings.get().matter.expose_house_modes {
        return Err(AppError::Forbidden(
            "le mode de la maison n'est pas exposé au pont Matter".into(),
        ));
    }
    Ok(Json(house::set_mode(&state, input.mode, matter::SOURCE).await?))
}

pub async fn report(
    State(state): State<AppState>,
    _: Bridge,
    ApiJson(report): ApiJson<BridgeReport>,
) -> AppResult<StatusCode> {
    matter::validate_report(&report)?;
    state.matter.record(&state, report);
    Ok(StatusCode::NO_CONTENT)
}

/// Canal temps réel du pont : états des équipements exposés, mode de la
/// maison et changements de configuration.
pub async fn events(ws: WebSocketUpgrade, State(state): State<AppState>, _: Bridge) -> Response {
    ws.max_message_size(16 * 1024)
        .on_upgrade(move |socket| session(socket, state))
}

async fn session(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.hub.subscribe();
    let mut settings = state.settings.subscribe();
    let mut exposed = state.settings.get().matter.devices;
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            changed = settings.changed() => {
                if changed.is_err() {
                    break;
                }
                exposed = state.settings.get().matter.devices;
            }
            msg = rx.recv() => match msg {
                Ok(text) => {
                    if !matter::should_forward(&text, &exposed) {
                        continue;
                    }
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
            _ = state.shutdown.cancelled() => {
                let _ = sender.send(Message::Close(None)).await;
                break;
            }
        }
    }
}
