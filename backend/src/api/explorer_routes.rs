//! Explorateur MQTT : arbre des topics observés, détail et historique d'un
//! topic, écoute de tous les topics et publication manuelle.

use axum::{Json, extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::Admin,
    error::{ApiJson, ApiQuery, AppError, AppResult, Validator},
    events::{Category, NewEvent, Severity},
    mqtt::{
        MqttStatus,
        diagnostics::{ExplorerSnapshot, TopicDetail},
        topic::validate_topic_name,
    },
    state::AppState,
};

/// Payload publié depuis l'explorateur (texte UTF-8).
const MAX_PUBLISH_BYTES: usize = 32 * 1024;

#[derive(Debug, Deserialize)]
pub struct TopicsQuery {
    pub since: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct TopicsResponse {
    pub status: MqttStatus,
    pub listening_until: Option<DateTime<Utc>>,
    /// Publication autorisée (commandes MQTT activées dans la sécurité).
    pub publish_enabled: bool,
    #[serde(flatten)]
    pub snapshot: ExplorerSnapshot,
}

pub async fn topics(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiQuery(q): ApiQuery<TopicsQuery>,
) -> Json<TopicsResponse> {
    Json(TopicsResponse {
        status: state.mqtt.status(),
        listening_until: state.diagnostics.listening_until(),
        publish_enabled: state.settings.get().security.device_commands_enabled,
        snapshot: state.diagnostics.explorer(q.since),
    })
}

#[derive(Debug, Deserialize)]
pub struct TopicQuery {
    pub topic: String,
}

pub async fn topic(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiQuery(q): ApiQuery<TopicQuery>,
) -> AppResult<Json<TopicDetail>> {
    state
        .diagnostics
        .topic(&q.topic)
        .map(Json)
        .ok_or_else(|| AppError::NotFound("topic non observé".into()))
}

#[derive(Debug, Deserialize)]
pub struct ListenInput {
    pub enabled: bool,
}

/// Souscrit `#` et `$SYS/#` tant que l'explorateur prolonge l'écoute, puis
/// revient aux abonnements habituels.
pub async fn listen(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiJson(input): ApiJson<ListenInput>,
) -> Json<Value> {
    if !input.enabled {
        if state.diagnostics.stop_listening() {
            state.mqtt.request_resubscribe();
        }
        return Json(json!({ "listening_until": null }));
    }
    let (ends_at, started) = state.diagnostics.keep_listening();
    if started {
        state.mqtt.request_resubscribe();
        let app = state.clone();
        tokio::spawn(async move {
            // L'écoute est prolongée tant que l'explorateur reste ouvert.
            while let Some(end) = app.diagnostics.listening_until() {
                let wait = (end - Utc::now()).to_std().unwrap_or_default();
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = app.shutdown.cancelled() => return,
                }
            }
            app.mqtt.request_resubscribe();
        });
    }
    Json(json!({ "listening_until": ends_at }))
}

#[derive(Debug, Deserialize)]
pub struct PublishInput {
    pub topic: String,
    #[serde(default)]
    pub payload: String,
    #[serde(default)]
    pub qos: u8,
    #[serde(default)]
    pub retain: bool,
}

pub async fn publish(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<PublishInput>,
) -> AppResult<StatusCode> {
    if !state.settings.get().security.device_commands_enabled {
        return Err(AppError::Forbidden(
            "l'envoi de messages MQTT est désactivé (Configuration > Sécurité)".into(),
        ));
    }
    let mut v = Validator::new();
    if let Err(e) = validate_topic_name(&input.topic) {
        v.add("topic", e);
    }
    v.check(
        !input.topic.starts_with('$'),
        "topic",
        "les topics commençant par $ sont réservés au broker",
    );
    v.check(
        input.payload.len() <= MAX_PUBLISH_BYTES,
        "payload",
        format!("{} Ko maximum", MAX_PUBLISH_BYTES / 1024),
    );
    v.check(input.qos <= 2, "qos", "QoS 0, 1 ou 2");
    v.finish()?;
    let clears_retained = input.retain && input.payload.is_empty();
    state
        .mqtt
        .publish(&input.topic, input.payload.into_bytes(), input.qos, input.retain)
        .await
        .map_err(AppError::Unavailable)?;
    // Le contenu n'est pas journalisé : il peut contenir un secret.
    let message = if clears_retained {
        format!("Message retenu effacé sur « {} »", input.topic)
    } else {
        format!(
            "Message MQTT publié depuis l'explorateur sur « {} »{}",
            input.topic,
            if input.retain { " (retenu)" } else { "" }
        )
    };
    state.events.emit(NewEvent::new(
        Category::Mqtt,
        Severity::Info,
        format!("user:{}", user.username),
        message,
    ));
    Ok(StatusCode::NO_CONTENT)
}
