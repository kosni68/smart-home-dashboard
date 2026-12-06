//! Découverte automatique des capteurs : propositions, scan ponctuel, ajout
//! en un clic et propositions écartées.

use axum::{Json, extract::State, http::StatusCode};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    auth::Admin,
    devices::{self, BindingInput, DeviceInput, DeviceRow},
    error::{ApiJson, ApiPath, AppError, AppResult},
    events::{Category, NewEvent, Severity},
    state::AppState,
};

/// Un topic est-il déjà lié à un équipement ?
fn is_bound(state: &AppState) -> impl Fn(&str) -> bool + '_ {
    |topic| !state.sensors.matching_bindings(topic).is_empty() || state.climate.uses_topic(topic)
}

/// Un topic est-il déjà commandé ou suivi par un volet, une prise ou un climatiseur ?
fn is_controlled(state: &AppState) -> impl Fn(&str) -> bool + '_ {
    |topic| state.devices.uses_topic(topic) || state.climate.uses_topic(topic)
}

fn audit(state: &AppState, who: &str, message: String) {
    state.events.emit(NewEvent::new(
        Category::Config,
        Severity::Info,
        format!("user:{who}"),
        message,
    ));
}

pub async fn list(State(state): State<AppState>, Admin(_): Admin) -> AppResult<Json<Value>> {
    Ok(Json(json!({
        "auto_discovery": state.settings.get().mqtt.auto_discovery,
        "scan_ends_at": state.discovery.scan_ends_at(),
        "devices": state.discovery.snapshot(is_bound(&state), is_controlled(&state)),
    })))
}

/// Souscrit `#` pendant la durée du scan (messages retenus renvoyés même si
/// l'explorateur l'a déjà souscrit), puis revient aux abonnements habituels.
/// Les modules Shelly en ligne sont interrogés à la réception de leur topic
/// `<préfixe>/online`.
pub async fn scan(State(state): State<AppState>, Admin(user): Admin) -> AppResult<(StatusCode, Json<Value>)> {
    if !state.mqtt.is_connected() {
        return Err(AppError::Unavailable(
            "broker MQTT non connecté : recherche impossible".into(),
        ));
    }
    let running = state.discovery.scanning();
    let ends_at = state.discovery.start_scan();
    state.mqtt.request_rescan();
    if !running {
        let app = state.clone();
        tokio::spawn(async move {
            // Le scan peut être prolongé par une nouvelle demande.
            while let Some(end) = app.discovery.scan_ends_at() {
                let wait = (end - Utc::now()).to_std().unwrap_or_default();
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = app.shutdown.cancelled() => return,
                }
            }
            app.mqtt.request_resubscribe();
        });
        audit(&state, &user.username, "Recherche de capteurs MQTT lancée".into());
    }
    Ok((StatusCode::ACCEPTED, Json(json!({ "ends_at": ends_at }))))
}

#[derive(Debug, Deserialize)]
pub struct AdoptInput {
    pub name: String,
    #[serde(default)]
    pub room_id: Option<Uuid>,
}

/// Crée l'équipement et ses liaisons d'après la proposition ; un volet est
/// créé avec sa configuration de commande, sans liaison.
pub async fn adopt(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(key): ApiPath<String>,
    ApiJson(input): ApiJson<AdoptInput>,
) -> AppResult<(StatusCode, Json<DeviceRow>)> {
    let found = state
        .discovery
        .get(&key, is_bound(&state), is_controlled(&state))
        .ok_or_else(|| AppError::not_found("capteur découvert"))?;
    if found.configured {
        return Err(AppError::Conflict("ce capteur est déjà lié à un équipement".into()));
    }
    let (kind, capabilities, config) = match &found.shutter {
        Some(s) => (
            "shutter",
            Some(serde_json::to_value(&s.capabilities).map_err(anyhow::Error::from)?),
            Some(serde_json::to_value(&s.config).map_err(anyhow::Error::from)?),
        ),
        None if found.bindings.is_empty() => {
            return Err(AppError::BadRequest(
                "aucune mesure prise en charge pour ce capteur".into(),
            ));
        }
        None => ("sensor", None, None),
    };
    let device = devices::create_device(
        &state.db,
        DeviceInput {
            name: input.name,
            room_id: input.room_id,
            kind: kind.into(),
            enabled: true,
            capabilities,
            config,
        },
    )
    .await?;
    let count = found.bindings.len();
    for b in found.bindings {
        let input = BindingInput {
            topic: b.topic,
            include_subtopics: b.include_subtopics,
            enabled: true,
            decoder: b.decoder,
            stale_after_seconds: b.stale_after_seconds,
            offline_after_seconds: b.offline_after_seconds,
        };
        if let Err(e) = devices::create_binding(&state.db, device.id, input).await {
            let _ = devices::delete_device(&state.db, device.id).await;
            return Err(e);
        }
    }
    state.reload_registries().await?;
    let message = match &found.shutter {
        Some(_) => format!("Volet découvert « {} » ajouté", device.name),
        None => format!("Capteur découvert « {} » ajouté ({count} liaison(s) MQTT)", device.name),
    };
    audit(&state, &user.username, message);
    for entity in ["devices", "bindings"] {
        state.hub.publish("config_changed", &json!({ "entity": entity }));
    }
    Ok((StatusCode::CREATED, Json(device)))
}

#[derive(Debug, Deserialize)]
pub struct IgnoredInput {
    pub ignored: bool,
}

pub async fn set_ignored(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(key): ApiPath<String>,
    ApiJson(input): ApiJson<IgnoredInput>,
) -> AppResult<StatusCode> {
    if key.len() != 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::not_found("capteur découvert"));
    }
    state.discovery.set_ignored(&state.db, &key, input.ignored).await?;
    Ok(StatusCode::NO_CONTENT)
}
