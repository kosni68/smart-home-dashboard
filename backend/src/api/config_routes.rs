use std::time::Duration;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    alerts::{self, AlertRule, AlertRuleInput, Notification, NotificationKind},
    auth::{self, Admin, Viewer},
    automation::{self, RuleInput, RuleRow, RunRow},
    babyphone,
    cameras::{
        self, CameraInput, CameraView, onvif, probe,
        recording::{self, RecordInput, RecordingRow},
        timeline,
    },
    config::Secret,
    crypto,
    devices::{
        self, BindingInput, BindingRow, DeviceInput, DeviceRow,
        shelly_http::{self, ShellyProbe},
    },
    energy,
    error::{ApiJson, ApiPath, ApiQuery, AppError, AppResult},
    events::{Category, NewEvent, Severity},
    matter,
    mqtt::{self, MqttStatus, PASSWORD_SECRET_KEY, PasswordSource, broker, diagnostics::DiagnosticsSnapshot},
    netguard::{is_valid_hostname, parse_stream_url},
    push,
    rooms::{self, Room, RoomInput},
    sensors::decoder::{self, DecodeOutcome, DecoderConfig, FieldSuggestion, PayloadKind},
    settings::{PushSettings, Section, Settings},
    state::AppState,
};

fn changed(state: &AppState, entity: &str) {
    state.hub.publish("config_changed", &json!({ "entity": entity }));
}

fn audit(state: &AppState, who: &str, message: String) {
    state.events.emit(NewEvent::new(
        Category::Config,
        Severity::Info,
        format!("user:{who}"),
        message,
    ));
}

// ---------------------------------------------------------------------------
// Pièces
// ---------------------------------------------------------------------------

pub async fn list_rooms(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<Room>>> {
    Ok(Json(rooms::list(&state.db).await?))
}

pub async fn create_room(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<RoomInput>,
) -> AppResult<(StatusCode, Json<Room>)> {
    let room = rooms::create(&state.db, input).await?;
    state.reload_registries().await?;
    audit(&state, &user.username, format!("Pièce « {} » ajoutée", room.name));
    changed(&state, "rooms");
    Ok((StatusCode::CREATED, Json(room)))
}

pub async fn update_room(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<RoomInput>,
) -> AppResult<Json<Room>> {
    let room = rooms::update(&state.db, id, input).await?;
    state.reload_registries().await?;
    audit(&state, &user.username, format!("Pièce « {} » modifiée", room.name));
    changed(&state, "rooms");
    Ok(Json(room))
}

pub async fn delete_room(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    rooms::delete(&state.db, id).await?;
    state.reload_registries().await?;
    audit(
        &state,
        &user.username,
        "Pièce supprimée (équipements conservés sans pièce)".into(),
    );
    changed(&state, "rooms");
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Équipements et liaisons MQTT
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct DeviceQuery {
    pub room_id: Option<Uuid>,
    pub kind: Option<String>,
}

pub async fn list_devices(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<DeviceQuery>,
) -> AppResult<Json<Vec<DeviceRow>>> {
    Ok(Json(
        devices::list_devices(&state.db, q.room_id, q.kind.as_deref()).await?,
    ))
}

pub async fn get_device(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<DeviceRow>> {
    devices::get_device(&state.db, id)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::not_found("équipement"))
}

pub async fn create_device(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<DeviceInput>,
) -> AppResult<(StatusCode, Json<DeviceRow>)> {
    let device = devices::create_device(&state.db, input).await?;
    state.reload_registries().await?;
    audit(
        &state,
        &user.username,
        format!("Équipement « {} » ({}) ajouté", device.name, device.kind),
    );
    changed(&state, "devices");
    Ok((StatusCode::CREATED, Json(device)))
}

pub async fn update_device(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<DeviceInput>,
) -> AppResult<Json<DeviceRow>> {
    let device = devices::update_device(&state.db, id, input).await?;
    state.reload_registries().await?;
    state.automation.request_reload();
    audit(
        &state,
        &user.username,
        format!("Équipement « {} » modifié", device.name),
    );
    changed(&state, "devices");
    Ok(Json(device))
}

#[derive(Debug, Deserialize)]
pub struct ShellyProbeInput {
    pub host: String,
}

/// Interroge un module Shelly en lecture seule (modèle, MAC, volets), pour
/// configurer un volet piloté en HTTP. Rien n'est enregistré.
pub async fn probe_shelly(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiJson(input): ApiJson<ShellyProbeInput>,
) -> AppResult<Json<ShellyProbe>> {
    let host = input.host.trim();
    if host.is_empty() {
        return Err(AppError::field("host", "adresse du module requise"));
    }
    if !is_valid_hostname(host) {
        return Err(AppError::field(
            "host",
            "adresse IP ou nom d'hôte attendu, sans « http:// » ni port",
        ));
    }
    let addrs = state
        .network
        .resolve_and_check(host, 80)
        .await
        .map_err(|e| AppError::field("host", e))?;
    let addr = addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or(addrs.first())
        .copied()
        .ok_or_else(|| AppError::field("host", format!("aucune adresse trouvée pour « {host} »")))?;
    shelly_http::probe(state.devices.shelly_client(), addr)
        .await
        .map(Json)
        .map_err(|e| AppError::field("host", e))
}

pub async fn delete_device(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    let name = devices::get_device(&state.db, id)
        .await?
        .map(|d| d.name)
        .unwrap_or_default();
    devices::delete_device(&state.db, id).await?;
    state.reload_registries().await?;
    state.automation.request_reload();
    audit(
        &state,
        &user.username,
        format!("Équipement « {name} » supprimé avec son historique"),
    );
    changed(&state, "devices");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_bindings(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<Vec<BindingRow>>> {
    Ok(Json(devices::list_bindings(&state.db, Some(id)).await?))
}

pub async fn all_bindings(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<BindingRow>>> {
    Ok(Json(devices::list_bindings(&state.db, None).await?))
}

pub async fn create_binding(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(device_id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<BindingInput>,
) -> AppResult<(StatusCode, Json<BindingRow>)> {
    let binding = devices::create_binding(&state.db, device_id, input).await?;
    state.reload_registries().await?;
    audit(
        &state,
        &user.username,
        format!("Topic MQTT « {} » associé à un équipement", binding.topic),
    );
    changed(&state, "bindings");
    Ok((StatusCode::CREATED, Json(binding)))
}

pub async fn update_binding(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<BindingInput>,
) -> AppResult<Json<BindingRow>> {
    let binding = devices::update_binding(&state.db, id, input).await?;
    state.reload_registries().await?;
    audit(
        &state,
        &user.username,
        format!("Liaison MQTT « {} » modifiée", binding.topic),
    );
    changed(&state, "bindings");
    Ok(Json(binding))
}

pub async fn delete_binding(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    devices::delete_binding(&state.db, id).await?;
    state.reload_registries().await?;
    audit(&state, &user.username, "Liaison MQTT supprimée".into());
    changed(&state, "bindings");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct PreviewInput {
    pub decoder: DecoderConfig,
    pub payload: String,
    /// Topic du message d'exemple (statuts Shelly `…/status/smoke:0`).
    #[serde(default)]
    pub topic: String,
}

#[derive(Debug, Serialize)]
pub struct PreviewResult {
    pub payload_kind: PayloadKind,
    pub config_errors: Vec<crate::error::FieldError>,
    pub outcome: Option<DecodeOutcome>,
    pub error: Option<String>,
    pub suggestions: Vec<FieldSuggestion>,
}

/// Teste un décodeur sur un payload d'exemple, sans rien enregistrer.
pub async fn preview_decoder(Admin(_): Admin, ApiJson(input): ApiJson<PreviewInput>) -> AppResult<Json<PreviewResult>> {
    if input.payload.len() > 32 * 1024 {
        return Err(AppError::field("payload", "payload d'exemple trop volumineux"));
    }
    let bytes = input.payload.as_bytes();
    let config_errors = decoder::validate_config(&input.decoder);
    let (outcome, error) = if config_errors.is_empty() {
        match decoder::decode(&input.decoder, &input.topic, bytes) {
            Ok(o) => (Some(o), None),
            Err(e) => (None, Some(e.0)),
        }
    } else {
        (None, None)
    };
    Ok(Json(PreviewResult {
        payload_kind: decoder::classify_payload(bytes),
        config_errors,
        outcome,
        error,
        suggestions: decoder::suggest_fields(bytes),
    }))
}

// ---------------------------------------------------------------------------
// Caméras
// ---------------------------------------------------------------------------

async fn camera_view(state: &AppState, cam: &cameras::CameraRow, admin: bool) -> CameraView {
    let has_credentials = if admin {
        cameras::has_credentials(&state.db, cam.id).await
    } else {
        false
    };
    cameras::to_view(cam, state.cameras.status(cam.id), admin, has_credentials)
}

pub async fn list_cameras(State(state): State<AppState>, Viewer(user): Viewer) -> AppResult<Json<Vec<CameraView>>> {
    let mut out = Vec::new();
    for cam in cameras::list_cameras(&state.db).await? {
        out.push(camera_view(&state, &cam, user.is_admin()).await);
    }
    Ok(Json(out))
}

pub async fn create_camera(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<CameraInput>,
) -> AppResult<(StatusCode, Json<CameraView>)> {
    let cam = cameras::create_camera(&state, input).await?;
    state.cameras.request_sync();
    audit(&state, &user.username, format!("Caméra « {} » ajoutée", cam.name));
    changed(&state, "cameras");
    Ok((StatusCode::CREATED, Json(camera_view(&state, &cam, true).await)))
}

pub async fn update_camera(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<CameraInput>,
) -> AppResult<Json<CameraView>> {
    let cam = cameras::update_camera(&state, id, input).await?;
    state.cameras.request_sync();
    audit(&state, &user.username, format!("Caméra « {} » modifiée", cam.name));
    changed(&state, "cameras");
    Ok(Json(camera_view(&state, &cam, true).await))
}

pub async fn delete_camera(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    cameras::delete_camera(&state, id).await?;
    state.cameras.request_sync();
    audit(&state, &user.username, "Caméra supprimée".into());
    changed(&state, "cameras");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
pub struct CameraTest {
    pub main: probe::ProbeResult,
    pub substream: Option<probe::ProbeResult>,
    /// Service ONVIF (événements, photo) sur le port configuré.
    pub onvif: onvif::OnvifProbe,
}

pub async fn test_camera(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<CameraTest>> {
    let cam = cameras::get_camera(&state.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("caméra"))?;
    let run = |url: String| {
        let network = state.network.clone();
        async move {
            let parsed = parse_stream_url(&url).map_err(AppError::BadRequest)?;
            network
                .resolve_and_check(&parsed.host, parsed.port)
                .await
                .map_err(AppError::Forbidden)?;
            Ok::<_, AppError>(probe::probe_stream(&parsed.sanitized, &parsed.host, parsed.port).await)
        }
    };
    let main = run(cam.stream_url.clone()).await?;
    let substream = match cam.substream_url.clone() {
        Some(url) => Some(run(url).await?),
        None => None,
    };
    let onvif = {
        let parsed = parse_stream_url(&cam.stream_url).map_err(AppError::BadRequest)?;
        let port = u16::try_from(cam.onvif_port).unwrap_or(onvif::DEFAULT_PORT);
        let addrs = state
            .network
            .resolve_and_check(&parsed.host, port)
            .await
            .map_err(AppError::Forbidden)?;
        let creds = cameras::camera_credentials(&state, cam.id).await?;
        onvif::probe(&parsed.host, port, addrs[0], creds).await
    };
    Ok(Json(CameraTest { main, substream, onvif }))
}

pub async fn start_recording(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<RecordInput>,
) -> AppResult<(StatusCode, Json<RecordingRow>)> {
    let reason = input.reason.unwrap_or_else(|| "Enregistrement manuel".into());
    let row = recording::start(&state, id, input.seconds, &reason, &format!("user:{}", user.username)).await?;
    Ok((StatusCode::ACCEPTED, Json(row)))
}

pub async fn stop_recording(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    recording::stop(&state, id)?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn delete_recording(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    let row = recording::delete(&state, id).await?;
    audit(
        &state,
        &user.username,
        format!("Enregistrement vidéo supprimé : {}", row.reason),
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_detection(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<i64>,
) -> AppResult<StatusCode> {
    let deleted = timeline::delete(&state, &[id]).await?;
    let row = deleted
        .detections
        .first()
        .ok_or_else(|| AppError::not_found("détection"))?;
    let camera = cameras::get_camera(&state.db, row.camera_id)
        .await?
        .map_or_else(|| "caméra supprimée".to_string(), |c| c.name);
    let tz: chrono_tz::Tz = state
        .settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris);
    let kind = if row.detection == "person" {
        "personne"
    } else {
        "mouvement"
    };
    audit(
        &state,
        &user.username,
        format!(
            "Détection supprimée de la chronologie : {kind}, {camera}, {}{}",
            row.started_at.with_timezone(&tz).format("%d/%m/%Y %H:%M:%S"),
            if deleted.videos > 0 { " (vidéo effacée)" } else { "" }
        ),
    );
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
pub struct DeletedDetections {
    pub deleted: usize,
    pub videos: usize,
}

/// Suppression groupée (sélection de la chronologie).
pub async fn delete_detections(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<timeline::Selection>,
) -> AppResult<Json<DeletedDetections>> {
    let ids = input.checked()?;
    let deleted = timeline::delete(&state, &ids).await?;
    let result = DeletedDetections {
        deleted: deleted.detections.len(),
        videos: deleted.videos,
    };
    if result.deleted > 0 {
        audit(
            &state,
            &user.username,
            format!(
                "{} détection(s) supprimée(s) de la chronologie, {} vidéo(s) effacée(s)",
                result.deleted, result.videos
            ),
        );
    }
    Ok(Json(result))
}

// ---------------------------------------------------------------------------
// Paramètres
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct SettingsResponse {
    #[serde(flatten)]
    pub settings: Value,
    pub meta: Value,
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Viewer(user): Viewer,
) -> AppResult<Json<SettingsResponse>> {
    let s: Settings = state.settings.get();
    if user.is_admin() {
        let ui_password = crypto::secret_exists(&state.db, PASSWORD_SECRET_KEY).await?;
        let password_source = if ui_password {
            PasswordSource::Interface
        } else if state.config.mqtt.password.is_some() {
            PasswordSource::Environment
        } else {
            PasswordSource::None
        };
        Ok(Json(SettingsResponse {
            settings: serde_json::to_value(&s).map_err(anyhow::Error::from)?,
            meta: json!({
                "mqtt_password_source": password_source,
                "mqtt_broker": {
                    "available": state.config.mqtt.broker_config_dir.is_some(),
                    "public_port": state.config.mqtt.broker_public_port,
                    "public_host": state.config.mqtt.broker_public_host,
                    "dashboard_username": broker::DASHBOARD_USERNAME,
                },
                "allowed_networks": state.config.allowed_networks.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "cookie_secure": auth::cookie_secure(&headers, &state.config),
                "gateway_enabled": state.config.mediamtx.enabled,
                "push_token_set": crypto::secret_exists(&state.db, push::TOKEN_SECRET_KEY).await?,
                "push_status": state.push.status(),
                "web_push_status": state.web_push.status(),
            }),
        }))
    } else {
        Ok(Json(SettingsResponse {
            settings: json!({
                "general": s.general,
                "cameras": s.cameras,
                "comfort": s.comfort,
                "babyphone": s.babyphone,
                "security": { "anonymous_read": s.security.anonymous_read, "device_commands_enabled": s.security.device_commands_enabled },
                "automation": { "emergency_stop": s.automation.emergency_stop },
            }),
            meta: json!({}),
        }))
    }
}

pub async fn put_settings(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(section): ApiPath<String>,
    ApiJson(value): ApiJson<Value>,
) -> AppResult<Json<Value>> {
    let section: Section = section.parse().map_err(AppError::NotFound)?;
    match section {
        Section::Mqtt => {
            let host = value
                .get("host")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let port = value.get("port").and_then(Value::as_u64).unwrap_or(1883) as u16;
            if !host.is_empty() && host != state.config.mqtt.host {
                state
                    .network
                    .resolve_and_check(&host, port)
                    .await
                    .map_err(|e| AppError::field("host", e))?;
            }
        }
        Section::General => {
            if let Some(id) = value.get("outdoor_device_id").and_then(Value::as_str) {
                let id: Uuid = id
                    .parse()
                    .map_err(|_| AppError::field("outdoor_device_id", "identifiant invalide"))?;
                if devices::get_device(&state.db, id).await?.is_none() {
                    return Err(AppError::field("outdoor_device_id", "équipement introuvable"));
                }
            }
        }
        Section::Energy => {
            let parsed: energy::EnergySettings = serde_json::from_value(value.clone())
                .map_err(|e| AppError::BadRequest(format!("paramètres énergie invalides : {e}")))?;
            energy::validate_roles(&state.db, &parsed.roles).await?;
        }
        Section::Notifications => {
            if let Some(p) = value.get("push").cloned() {
                let p: PushSettings = serde_json::from_value(p)
                    .map_err(|e| AppError::BadRequest(format!("paramètres push invalides : {e}")))?;
                check_push_server(&state, &p).await?;
            }
        }
        Section::Matter => {
            let parsed: matter::MatterSettings = serde_json::from_value(value.clone())
                .map_err(|e| AppError::BadRequest(format!("paramètres Matter invalides : {e}")))?;
            matter::check_devices(&state, &parsed).await?;
        }
        Section::Babyphone => {
            let parsed: babyphone::BabyphoneSettings = serde_json::from_value(value.clone())
                .map_err(|e| AppError::BadRequest(format!("paramètres du babyphone invalides : {e}")))?;
            babyphone::check_references(&state, &parsed).await?;
        }
        _ => {}
    }
    let updated = state.settings.update(&state.db, section, value).await?;
    if section == Section::Cameras {
        // Création ou suppression des chemins d'enregistrement.
        state.cameras.request_sync();
    }
    audit(
        &state,
        &user.username,
        format!("Paramètres « {} » modifiés", section.as_str()),
    );
    state.hub.publish(
        "config_changed",
        &json!({ "entity": "settings", "section": section.as_str() }),
    );
    Ok(Json(crate::settings::section_value(&updated, section)))
}

// ---------------------------------------------------------------------------
// Notifications push
// ---------------------------------------------------------------------------

async fn check_push_server(state: &AppState, p: &PushSettings) -> AppResult<()> {
    push::check_server(&state.network, p).await
}

#[derive(Debug, Deserialize)]
pub struct TokenInput {
    pub token: String,
}

pub async fn set_push_token(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<TokenInput>,
) -> AppResult<StatusCode> {
    let token = input.token.trim();
    if token.is_empty() || token.chars().count() > 512 || token.chars().any(char::is_control) {
        return Err(AppError::field("token", "1 à 512 caractères imprimables"));
    }
    crypto::put_secret(&state.db, &state.crypto, push::TOKEN_SECRET_KEY, token).await?;
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        "Jeton des notifications push modifié",
    ));
    Ok(StatusCode::NO_CONTENT)
}

pub async fn clear_push_token(State(state): State<AppState>, Admin(user): Admin) -> AppResult<StatusCode> {
    crypto::delete_secret(&state.db, push::TOKEN_SECRET_KEY).await?;
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        "Jeton des notifications push supprimé",
    ));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Default, Deserialize)]
pub struct PushTestInput {
    /// Paramètres à tester (brouillon non enregistré) ; à défaut, ceux enregistrés.
    #[serde(default)]
    pub push: Option<PushSettings>,
}

/// Envoie une notification de test et renvoie le résultat immédiatement.
pub async fn test_push(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<PushTestInput>,
) -> AppResult<Json<Value>> {
    let settings = match input.push {
        Some(p) => {
            let errors = push::validate_settings(&PushSettings {
                enabled: true,
                ..p.clone()
            });
            if !errors.is_empty() {
                return Err(AppError::Validation(errors));
            }
            check_push_server(&state, &p).await?;
            p
        }
        None => state.settings.get().notifications.push,
    };
    let token = push::load_token(&state).await.map_err(AppError::Unavailable)?;
    let notification = Notification {
        kind: NotificationKind::Alert,
        title: "Test de notification".into(),
        message: format!(
            "Notification de test envoyée depuis le tableau de bord par {}.",
            user.username
        ),
        severity: Severity::Info,
        alert_id: None,
        ts: chrono::Utc::now(),
        image: None,
    };
    Ok(Json(
        match push::send(&state.network, &settings, token.as_deref(), &notification).await {
            Ok(()) => json!({ "ok": true, "message": "Notification envoyée : vérifiez votre téléphone." }),
            Err(message) => json!({ "ok": false, "message": message }),
        },
    ))
}

// ---------------------------------------------------------------------------
// MQTT
// ---------------------------------------------------------------------------

pub async fn mqtt_status(State(state): State<AppState>, Viewer(_): Viewer) -> Json<MqttStatus> {
    Json(state.mqtt.status())
}

#[derive(Debug, Deserialize)]
pub struct PasswordInput {
    pub password: String,
}

pub async fn set_mqtt_password(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<PasswordInput>,
) -> AppResult<StatusCode> {
    if input.password.is_empty() || input.password.chars().count() > 256 {
        return Err(AppError::field("password", "1 à 256 caractères"));
    }
    crypto::put_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY, &input.password).await?;
    state.mqtt.request_reconfigure();
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        "Mot de passe MQTT modifié depuis l'interface",
    ));
    Ok(StatusCode::NO_CONTENT)
}

pub async fn clear_mqtt_password(State(state): State<AppState>, Admin(user): Admin) -> AppResult<StatusCode> {
    crypto::delete_secret(&state.db, PASSWORD_SECRET_KEY).await?;
    state.mqtt.request_reconfigure();
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        "Mot de passe MQTT de l'interface supprimé (retour à MQTT_PASSWORD)",
    ));
    Ok(StatusCode::NO_CONTENT)
}

/// Comptes des modules sur le broker intégré (mots de passe jamais renvoyés).
pub async fn list_broker_accounts(
    State(state): State<AppState>,
    Admin(_): Admin,
) -> AppResult<Json<Vec<broker::BrokerAccount>>> {
    Ok(Json(broker::list_accounts(&state.db).await?))
}

pub async fn put_broker_account(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(username): ApiPath<String>,
    ApiJson(input): ApiJson<PasswordInput>,
) -> AppResult<StatusCode> {
    broker::validate_username(&username).map_err(|e| AppError::field("username", e))?;
    broker::validate_password(&input.password).map_err(|e| AppError::field("password", e))?;
    broker::put_account(&state.db, &username, &input.password).await?;
    broker::sync(&state).await?;
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        format!("Compte « {username} » du broker MQTT intégré enregistré"),
    ));
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_broker_account(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(username): ApiPath<String>,
) -> AppResult<StatusCode> {
    if !broker::delete_account(&state.db, &username).await? {
        return Err(AppError::not_found("compte"));
    }
    broker::sync(&state).await?;
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        format!("Compte « {username} » du broker MQTT intégré supprimé"),
    ));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Default, Deserialize)]
pub struct MqttTestInput {
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    /// Broker intégré (compte du tableau de bord) plutôt que le broker
    /// existant décrit par les champs précédents.
    #[serde(default)]
    pub internal: bool,
}

pub async fn test_mqtt(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiJson(input): ApiJson<MqttTestInput>,
) -> AppResult<Json<Value>> {
    let timeout = Duration::from_secs(6);
    let result = if input.internal {
        // Adresse fixée par l'environnement (réseau Docker) : pas de contrôle réseau.
        let cfg = mqtt::internal_config(&state).await;
        match &cfg.unavailable {
            Some(reason) => Err(reason.clone()),
            None => mqtt::test_connection(&cfg, timeout).await,
        }
    } else {
        let mut cfg = mqtt::external_config(&state).await;
        if let Some(host) = input.host.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()) {
            cfg.host = host;
        }
        if let Some(port) = input.port {
            cfg.port = port;
        }
        if let Some(user) = input.username {
            cfg.username = Some(user).filter(|u| !u.is_empty());
        }
        if let Some(password) = input.password.filter(|p| !p.is_empty()) {
            cfg.password = Some(Secret::new(password));
        }
        // Hôte de MQTT_HOST accepté tel quel, comme à l'enregistrement.
        if cfg.host != state.config.mqtt.host {
            state
                .network
                .resolve_and_check(&cfg.host, cfg.port)
                .await
                .map_err(|e| AppError::field("host", e))?;
        }
        mqtt::test_connection(&cfg, timeout).await
    };
    Ok(Json(match result {
        Ok(message) => json!({ "ok": true, "message": message }),
        Err(message) => json!({ "ok": false, "message": message }),
    }))
}

#[derive(Debug, Deserialize)]
pub struct DiagnosticsQuery {
    pub topic: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DiagnosticsResponse {
    pub status: MqttStatus,
    #[serde(flatten)]
    pub snapshot: DiagnosticsSnapshot,
}

pub async fn mqtt_diagnostics(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiQuery(q): ApiQuery<DiagnosticsQuery>,
) -> Json<DiagnosticsResponse> {
    let filter = q.topic.as_deref().map(str::trim).filter(|t| !t.is_empty());
    Json(DiagnosticsResponse {
        status: state.mqtt.status(),
        snapshot: state.diagnostics.snapshot(filter),
    })
}

pub async fn clear_mqtt_diagnostics(State(state): State<AppState>, Admin(_): Admin) -> StatusCode {
    state.diagnostics.clear();
    StatusCode::NO_CONTENT
}

// ---------------------------------------------------------------------------
// Règles d'alerte
// ---------------------------------------------------------------------------

pub async fn list_alert_rules(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<AlertRule>>> {
    Ok(Json(alerts::list_rules(&state.db).await?))
}

pub async fn create_alert_rule(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<AlertRuleInput>,
) -> AppResult<(StatusCode, Json<AlertRule>)> {
    let rule = alerts::create_rule(&state.db, input).await?;
    audit(
        &state,
        &user.username,
        format!("Règle d'alerte « {} » créée", rule.name),
    );
    changed(&state, "alert_rules");
    Ok((StatusCode::CREATED, Json(rule)))
}

pub async fn update_alert_rule(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<AlertRuleInput>,
) -> AppResult<Json<AlertRule>> {
    let rule = alerts::update_rule(&state.db, id, input).await?;
    audit(
        &state,
        &user.username,
        format!("Règle d'alerte « {} » modifiée", rule.name),
    );
    changed(&state, "alert_rules");
    Ok(Json(rule))
}

pub async fn delete_alert_rule(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    alerts::delete_rule(&state.db, id).await?;
    audit(&state, &user.username, "Règle d'alerte supprimée".into());
    changed(&state, "alert_rules");
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Scénarios
// ---------------------------------------------------------------------------

pub async fn list_automations(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<RuleRow>>> {
    Ok(Json(automation::list_rules(&state.db).await?))
}

pub async fn create_automation(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<RuleInput>,
) -> AppResult<(StatusCode, Json<RuleRow>)> {
    let rule = automation::create_rule(&state.db, input).await?;
    state.automation.request_reload();
    audit(&state, &user.username, format!("Scénario « {} » créé", rule.name));
    changed(&state, "automations");
    Ok((StatusCode::CREATED, Json(rule)))
}

pub async fn update_automation(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<RuleInput>,
) -> AppResult<Json<RuleRow>> {
    let rule = automation::update_rule(&state.db, id, input).await?;
    state.automation.request_reload();
    audit(&state, &user.username, format!("Scénario « {} » modifié", rule.name));
    changed(&state, "automations");
    Ok(Json(rule))
}

pub async fn delete_automation(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    automation::delete_rule(&state.db, id).await?;
    state.automation.request_reload();
    audit(&state, &user.username, "Scénario supprimé".into());
    changed(&state, "automations");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct EnabledInput {
    pub enabled: bool,
}

pub async fn set_automation_enabled(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<EnabledInput>,
) -> AppResult<Json<RuleRow>> {
    let rule = automation::set_enabled(&state.db, id, input.enabled).await?;
    state.automation.request_reload();
    audit(
        &state,
        &user.username,
        format!(
            "Scénario « {} » {}",
            rule.name,
            if rule.enabled { "activé" } else { "désactivé" }
        ),
    );
    changed(&state, "automations");
    Ok(Json(rule))
}

pub async fn validate_automation(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiJson(input): ApiJson<RuleInput>,
) -> AppResult<Json<Value>> {
    match automation::validate_input(&state.db, &input).await {
        Ok(()) => Ok(Json(json!({ "valid": true, "errors": [] }))),
        Err(AppError::Validation(errors)) => Ok(Json(json!({ "valid": false, "errors": errors }))),
        Err(e) => Err(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct RunsQuery {
    pub rule_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn automation_runs(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<RunsQuery>,
) -> AppResult<Json<Vec<RunRow>>> {
    Ok(Json(
        automation::list_runs(&state.db, q.rule_id, q.limit.unwrap_or(50)).await?,
    ))
}

pub async fn get_emergency_stop(State(state): State<AppState>, Viewer(_): Viewer) -> Json<Value> {
    Json(json!({ "active": state.settings.get().automation.emergency_stop }))
}

#[derive(Debug, Deserialize)]
pub struct EmergencyInput {
    pub active: bool,
}

pub async fn set_emergency_stop(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<EmergencyInput>,
) -> AppResult<Json<Value>> {
    state
        .settings
        .modify(&state.db, Section::Automation, |s| {
            s.automation.emergency_stop = input.active
        })
        .await?;
    state.events.emit(NewEvent::new(
        Category::Automation,
        if input.active {
            Severity::Critical
        } else {
            Severity::Warning
        },
        format!("user:{}", user.username),
        if input.active {
            "ARRÊT D'URGENCE activé : aucune commande automatisée ne sera envoyée"
        } else {
            "Arrêt d'urgence levé : les commandes automatisées sont de nouveau autorisées"
        },
    ));
    state.hub.publish(
        "config_changed",
        &json!({ "entity": "settings", "section": "automation" }),
    );
    Ok(Json(json!({ "active": input.active })))
}
