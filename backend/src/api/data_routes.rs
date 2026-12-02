use std::collections::BTreeSet;

use axum::{
    Json,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::{
    alerts::{self, AlertRecord},
    auth::{Admin, Authenticated, Viewer},
    cameras::{
        self, CameraView, GatewayStatus,
        recording::{self, RecordingRow, Video},
        timeline::{self, DetectionRow, Favorites, Timeline},
    },
    comfort::{self, ComfortReport, insights::ComfortInsights},
    devices::{
        self, CommandRecord, DeviceCommand, DeviceStateView,
        gate::{self, ControlMode, GateConfig},
        shutter::{ShutterCapabilities, ShutterCommand, ShutterConfig},
        switch::{self, SwitchConfig},
    },
    energy,
    error::{ApiJson, ApiPath, ApiQuery, AppError, AppResult},
    events::{self, EventFilter, EventRecord, Page},
    house::{self, HouseMode, HouseState},
    mqtt::MqttStatus,
    sensors::{
        SensorView,
        kinds::{KNOWN_KINDS, KindInfo, validate_kind_name},
    },
    state::AppState,
    storage::{self, history, persister::PersistStatsView},
    weather::{WeatherSnapshot, WeatherStatus},
};

pub async fn system_info() -> Json<Value> {
    Json(json!({ "name": "Smart Home Dashboard", "version": crate::VERSION }))
}

pub async fn sensors(State(state): State<AppState>, Viewer(_): Viewer) -> Json<Vec<SensorView>> {
    Json(state.sensors.views(Utc::now()))
}

pub async fn kinds(Viewer(_): Viewer) -> Json<&'static [KindInfo]> {
    Json(KNOWN_KINDS)
}

/// Source de mesure reçue : un équipement, un type de mesure et, quand la mesure
/// provient d'une liaison MQTT, le topic de cette liaison. Permet de choisir le
/// topic précis d'un équipement qui en expose plusieurs pour un même type.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct MeasurementSource {
    pub device_id: Uuid,
    pub device_name: String,
    pub kind: String,
    pub unit: String,
    pub topic: Option<String>,
}

/// Fenêtre au-delà de laquelle une source muette n'est plus proposée.
const MEASUREMENT_SOURCE_WINDOW_DAYS: i32 = 7;

/// Ne retient que les sources encore actives : mesure reçue récemment et, pour
/// une mesure MQTT, liaison toujours existante, activée et rattachée au même
/// équipement (les liaisons supprimées, désactivées ou recréées lors d'un import
/// laissent sinon des sources fantômes dans l'historique).
pub async fn measurement_sources(
    State(state): State<AppState>,
    Viewer(_): Viewer,
) -> AppResult<Json<Vec<MeasurementSource>>> {
    let rows = sqlx::query_as(
        "SELECT DISTINCT m.device_id, d.name AS device_name, m.kind, m.unit, b.topic
         FROM measurements m
         JOIN devices d ON d.id = m.device_id
         LEFT JOIN mqtt_bindings b ON b.id = m.binding_id
         WHERE m.ts > now() - make_interval(days => $1)
           AND d.enabled
           AND (m.binding_id IS NULL
                OR (b.id IS NOT NULL AND b.enabled AND b.device_id = m.device_id))
         ORDER BY d.name, m.kind, b.topic",
    )
    .bind(MEASUREMENT_SOURCE_WINDOW_DAYS)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    pub kind: String,
    #[serde(default)]
    pub range: Option<String>,
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
    /// Identifiants séparés par des virgules (par défaut : tous les capteurs).
    #[serde(default)]
    pub device_ids: Option<String>,
}

pub fn resolve_range(
    range: Option<&str>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> AppResult<(DateTime<Utc>, DateTime<Utc>)> {
    let to = to.unwrap_or(now);
    let from = match (range, from) {
        (_, Some(f)) => f,
        (Some("24h") | None, None) => to - Duration::hours(24),
        (Some("7d"), None) => to - Duration::days(7),
        (Some("30d"), None) => to - Duration::days(30),
        (Some("365d"), None) => to - Duration::days(365),
        (Some(other), None) => {
            return Err(AppError::field(
                "range",
                format!("période « {other} » inconnue (24h, 7d, 30d, 365d)"),
            ));
        }
    };
    if from >= to {
        return Err(AppError::field("from", "la date de début doit précéder la date de fin"));
    }
    if to - from > Duration::days(3 * 366) {
        return Err(AppError::field("from", "période limitée à 3 ans"));
    }
    Ok((from, to))
}

pub async fn history(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> AppResult<Json<history::HistoryResponse>> {
    validate_kind_name(&q.kind).map_err(|e| AppError::field("kind", e))?;
    let (from, to) = resolve_range(q.range.as_deref(), q.from, q.to, Utc::now())?;
    let ids = sensor_ids(&state, q.device_ids.as_deref())?;
    if ids.len() > 20 {
        return Err(AppError::field("device_ids", "20 séries maximum"));
    }
    let raw_days = state.settings.get().retention.raw_measurements_days;
    Ok(Json(
        history::query_history(&state.db, &ids, &q.kind, from, to, raw_days).await?,
    ))
}

fn sensor_ids(state: &AppState, list: Option<&str>) -> AppResult<Vec<Uuid>> {
    let ids: Vec<Uuid> = match list.filter(|s| !s.is_empty()) {
        Some(list) => list
            .split(',')
            .map(|s| s.trim().parse::<Uuid>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| AppError::field("device_ids", "identifiants invalides"))?,
        None => state
            .sensors
            .views(Utc::now())
            .into_iter()
            .map(|v| v.device_id)
            .collect(),
    };
    if ids.len() > 50 {
        return Err(AppError::field("device_ids", "50 capteurs maximum"));
    }
    Ok(ids)
}

#[derive(Debug, Deserialize)]
pub struct ExtremesQuery {
    pub kind: String,
    /// `today` (depuis minuit, heure locale) ou `24h`.
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub device_ids: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ExtremesResponse {
    pub kind: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub items: Vec<history::Extremes>,
}

pub async fn extremes(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<ExtremesQuery>,
) -> AppResult<Json<ExtremesResponse>> {
    validate_kind_name(&q.kind).map_err(|e| AppError::field("kind", e))?;
    let now = Utc::now();
    let from = match q.period.as_deref().unwrap_or("today") {
        "24h" => now - Duration::hours(24),
        "today" => {
            let tz: chrono_tz::Tz = state
                .settings
                .get()
                .general
                .timezone
                .parse()
                .unwrap_or(chrono_tz::Europe::Paris);
            let midnight = now.with_timezone(&tz).date_naive().and_time(NaiveTime::MIN);
            tz.from_local_datetime(&midnight)
                .earliest()
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(now - Duration::hours(24))
        }
        other => {
            return Err(AppError::field(
                "period",
                format!("période « {other} » inconnue (today, 24h)"),
            ));
        }
    };
    let ids = sensor_ids(&state, q.device_ids.as_deref())?;
    let items = history::query_extremes(&state.db, &ids, &q.kind, from, now).await?;
    Ok(Json(ExtremesResponse {
        kind: q.kind,
        from,
        to: now,
        items,
    }))
}

pub async fn comfort_report(State(state): State<AppState>, Viewer(_): Viewer) -> Json<ComfortReport> {
    Json(comfort::report(&state))
}

pub async fn comfort_insights(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<ComfortInsights>> {
    Ok(Json(comfort::insights::insights(&state).await?))
}

#[derive(Debug, Deserialize)]
pub struct RecordingsQuery {
    #[serde(default)]
    pub camera_id: Option<Uuid>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

pub async fn recordings(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<RecordingsQuery>,
) -> AppResult<Json<Page<RecordingRow>>> {
    Ok(Json(
        recording::list(&state.db, q.camera_id, q.limit.unwrap_or(20), q.offset.unwrap_or(0)).await?,
    ))
}

/// Vidéo MP4 d'un enregistrement : fichier avec requêtes partielles (avance
/// rapide) s'il est terminé, sinon redirection vers le serveur de relecture.
pub async fn recording_video(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
    request: Request,
) -> AppResult<Response> {
    Ok(match recording::video(&state, id).await? {
        Video::File(file) => {
            let Ok(response) = ServeFile::new(file).oneshot(request).await;
            response.into_response()
        }
        Video::Redirect(url) => Redirect::temporary(&url).into_response(),
    })
}

#[derive(Debug, Deserialize)]
pub struct TimelineQuery {
    /// Journée locale (aujourd'hui par défaut).
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub camera_id: Option<Uuid>,
}

pub async fn camera_timeline(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<TimelineQuery>,
) -> AppResult<Json<Timeline>> {
    let tz: chrono_tz::Tz = state
        .settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris);
    let date = q.date.unwrap_or_else(|| Utc::now().with_timezone(&tz).date_naive());
    Ok(Json(timeline::day(&state.db, tz, date, q.camera_id).await?))
}

pub async fn detection_snapshot(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<i64>,
) -> AppResult<Response> {
    let bytes = timeline::snapshot_of(&state.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("photo"))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], bytes).into_response())
}

#[derive(Debug, Deserialize)]
pub struct FavoritesQuery {
    #[serde(default)]
    pub camera_id: Option<Uuid>,
}

pub async fn camera_favorites(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<FavoritesQuery>,
) -> AppResult<Json<Favorites>> {
    Ok(Json(timeline::favorites(&state.db, q.camera_id).await?))
}

#[derive(Debug, Deserialize)]
pub struct FavoriteInput {
    pub favorite: bool,
}

/// Met une détection en favoris (tout utilisateur connecté, comme
/// l'acquittement des alertes).
pub async fn set_detection_favorite(
    State(state): State<AppState>,
    Authenticated(_): Authenticated,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<FavoriteInput>,
) -> AppResult<Json<DetectionRow>> {
    timeline::set_favorite(&state, &[id], input.favorite)
        .await?
        .pop()
        .map(Json)
        .ok_or_else(|| AppError::not_found("détection"))
}

#[derive(Debug, Deserialize)]
pub struct FavoritesInput {
    pub ids: Vec<i64>,
    pub favorite: bool,
}

/// Favoris d'une sélection de détections ; renvoie celles qui existent.
pub async fn set_detections_favorite(
    State(state): State<AppState>,
    Authenticated(_): Authenticated,
    ApiJson(input): ApiJson<FavoritesInput>,
) -> AppResult<Json<Vec<DetectionRow>>> {
    let ids = timeline::Selection { ids: input.ids }.checked()?;
    Ok(Json(timeline::set_favorite(&state, &ids, input.favorite).await?))
}

pub async fn events(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(filter): ApiQuery<EventFilter>,
) -> AppResult<Json<Page<EventRecord>>> {
    if let Some(c) = &filter.category {
        c.parse::<events::Category>()
            .map_err(|e| AppError::field("category", e))?;
    }
    Ok(Json(events::list_events(&state.db, &filter).await?))
}

#[derive(Debug, Deserialize)]
pub struct AlertsQuery {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

pub async fn alerts(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<AlertsQuery>,
) -> AppResult<Json<Page<AlertRecord>>> {
    let status = q.status.as_deref().unwrap_or("all");
    if !["active", "resolved", "all"].contains(&status) {
        return Err(AppError::field("status", "valeurs possibles : active, resolved, all"));
    }
    Ok(Json(
        alerts::list_alerts(&state.db, status, q.limit.unwrap_or(50), q.offset.unwrap_or(0)).await?,
    ))
}

pub async fn ack_alert(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<AlertRecord>> {
    Ok(Json(alerts::acknowledge(&state, id, &user.username).await?))
}

#[derive(Debug, Serialize)]
pub struct WeatherResponse {
    pub enabled: bool,
    pub configured: bool,
    pub location_name: Option<String>,
    pub refresh_minutes: u32,
    pub snapshot: Option<WeatherSnapshot>,
    pub status: WeatherStatus,
    /// Données plus anciennes que deux intervalles d'actualisation.
    pub stale: bool,
}

fn weather_response(state: &AppState) -> WeatherResponse {
    let s = state.settings.get().weather;
    let snapshot = state.weather.snapshot();
    let stale = snapshot
        .as_ref()
        .is_some_and(|snap| (Utc::now() - snap.fetched_at).num_minutes() > i64::from(s.refresh_minutes) * 2 + 5);
    WeatherResponse {
        enabled: s.enabled,
        configured: s.latitude.is_some() && s.longitude.is_some(),
        location_name: s.location_name,
        refresh_minutes: s.refresh_minutes,
        snapshot,
        status: state.weather.status(),
        stale,
    }
}

pub async fn weather(State(state): State<AppState>, Viewer(_): Viewer) -> Json<WeatherResponse> {
    Json(weather_response(&state))
}

pub async fn weather_refresh(State(state): State<AppState>, Admin(_): Admin) -> AppResult<StatusCode> {
    let s = state.settings.get().weather;
    if !s.enabled || s.latitude.is_none() {
        return Err(AppError::Conflict("module météo non configuré".into()));
    }
    state.weather.request_refresh().map_err(AppError::TooManyRequests)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Debug, Deserialize)]
pub struct GeocodeQuery {
    pub q: String,
}

pub async fn geocode(
    State(state): State<AppState>,
    Admin(_): Admin,
    ApiQuery(q): ApiQuery<GeocodeQuery>,
) -> AppResult<Json<Value>> {
    let query = q.q.trim();
    if !(2..=100).contains(&query.chars().count()) {
        return Err(AppError::field("q", "2 à 100 caractères"));
    }
    let results = state.weather.geocode(query).await.map_err(AppError::Unavailable)?;
    Ok(Json(json!({ "results": results })))
}

pub async fn energy_summary(State(state): State<AppState>, Viewer(_): Viewer) -> Json<energy::EnergySummary> {
    let settings = state.settings.get();
    let weather = state.weather.snapshot().filter(|_| settings.weather.enabled);
    Json(
        energy::summary(
            &state.db,
            &state.sensors,
            &settings.energy,
            &settings.general.timezone,
            weather.as_ref().map(|w| &w.data),
        )
        .await,
    )
}

#[derive(Debug, Deserialize)]
pub struct EnergyHistoryQuery {
    pub role: String,
    #[serde(default)]
    pub period: Option<String>,
}

pub async fn energy_history(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiQuery(q): ApiQuery<EnergyHistoryQuery>,
) -> AppResult<Json<Value>> {
    let settings = state.settings.get();
    let metric = settings
        .energy
        .roles
        .entries()
        .into_iter()
        .find(|(role, _)| *role == q.role && role.ends_with("_total"))
        .ok_or_else(|| AppError::field("role", "rôle de compteur inconnu"))?
        .1
        .clone()
        .ok_or_else(|| AppError::Conflict("ce compteur n'est pas encore configuré".into()))?;
    let period = q.period.as_deref().unwrap_or("day");
    let from = match period {
        "day" => Utc::now() - Duration::days(32),
        "month" => Utc::now() - Duration::days(400),
        "year" => Utc::now() - Duration::days(6 * 366),
        _ => return Err(AppError::field("period", "valeurs possibles : day, month, year")),
    };
    let series = energy::energy_by_period(&state.db, &metric, period, from, &settings.general.timezone).await?;
    Ok(Json(
        json!({ "role": q.role, "period": period, "unit": "Wh", "series": series }),
    ))
}

#[derive(Debug, Serialize)]
pub struct ShutterView {
    pub id: Uuid,
    pub name: String,
    pub room_id: Option<Uuid>,
    pub enabled: bool,
    pub capabilities: ShutterCapabilities,
    pub configured: bool,
    pub has_feedback: bool,
    pub missing: Vec<String>,
    pub state: Option<DeviceStateView>,
    pub last_command: Option<CommandRecord>,
    pub pending_command: Option<Uuid>,
}

pub async fn shutters(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<ShutterView>>> {
    let rows = devices::list_devices(&state.db, None, Some("shutter")).await?;
    let mut out = Vec::new();
    for d in rows {
        let caps: ShutterCapabilities = serde_json::from_value(d.capabilities.clone()).unwrap_or_default();
        let cfg: ShutterConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
        let mut missing = Vec::new();
        if cfg.command_topic.as_deref().is_none_or(str::is_empty) {
            missing.push("topic de commande".to_string());
        }
        if !(caps.open || caps.close || caps.stop || caps.position) {
            missing.push("capacités".to_string());
        }
        for (enabled, payload, label) in [
            (caps.open, &cfg.payloads.open, "payload d'ouverture"),
            (caps.close, &cfg.payloads.close, "payload de fermeture"),
            (caps.stop, &cfg.payloads.stop, "payload d'arrêt"),
            (caps.position, &cfg.payloads.position, "modèle de position"),
        ] {
            if enabled && payload.as_deref().is_none_or(str::is_empty) {
                missing.push(label.to_string());
            }
        }
        let has_feedback = cfg.state_topic.as_deref().is_some_and(|t| !t.is_empty());
        if !has_feedback {
            missing.push("topic de retour d'état (confirmation)".to_string());
        }
        out.push(ShutterView {
            id: d.id,
            name: d.name,
            room_id: d.room_id,
            enabled: d.enabled,
            configured: missing.iter().all(|m| m.starts_with("topic de retour")),
            capabilities: caps,
            has_feedback,
            missing,
            state: state.devices.state_of(d.id),
            last_command: devices::last_command(&state.db, d.id).await?,
            pending_command: state.devices.pending_command(d.id),
        });
    }
    Ok(Json(out))
}

#[derive(Debug, Serialize)]
pub struct SwitchView {
    pub id: Uuid,
    pub name: String,
    pub room_id: Option<Uuid>,
    pub enabled: bool,
    pub configured: bool,
    pub has_feedback: bool,
    pub missing: Vec<String>,
    pub state: Option<DeviceStateView>,
    pub last_command: Option<CommandRecord>,
    pub pending_command: Option<Uuid>,
}

pub async fn switches(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<SwitchView>>> {
    let rows = devices::list_devices(&state.db, None, Some("switch")).await?;
    let mut out = Vec::new();
    for d in rows {
        let cfg: SwitchConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
        let missing = switch::missing(&cfg);
        out.push(SwitchView {
            id: d.id,
            name: d.name,
            room_id: d.room_id,
            enabled: d.enabled,
            configured: missing.is_empty(),
            has_feedback: cfg.state_topic.as_deref().is_some_and(|t| !t.is_empty()),
            missing,
            state: state.devices.state_of(d.id),
            last_command: devices::last_command(&state.db, d.id).await?,
            pending_command: state.devices.pending_command(d.id),
        });
    }
    Ok(Json(out))
}

#[derive(Debug, Serialize)]
pub struct GateView {
    pub id: Uuid,
    pub name: String,
    /// `garage_door` ou `gate`.
    pub kind: String,
    pub room_id: Option<Uuid>,
    pub enabled: bool,
    pub control: ControlMode,
    /// Arrêt disponible (commandes séparées avec payload d'arrêt).
    pub can_stop: bool,
    /// Ouverture piéton configurée.
    pub pedestrian: bool,
    pub configured: bool,
    pub has_feedback: bool,
    pub missing: Vec<String>,
    pub state: Option<DeviceStateView>,
    pub last_command: Option<CommandRecord>,
    pub pending_command: Option<Uuid>,
}

/// Portes de garage puis portails.
pub async fn gates(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Vec<GateView>>> {
    let mut out = Vec::new();
    for kind in gate::KINDS {
        for d in devices::list_devices(&state.db, None, Some(kind)).await? {
            let cfg: GateConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
            let missing = gate::missing(&cfg);
            out.push(GateView {
                id: d.id,
                name: d.name,
                kind: d.kind,
                room_id: d.room_id,
                enabled: d.enabled,
                control: cfg.control,
                can_stop: gate::can_stop(&cfg),
                pedestrian: gate::has_pedestrian(&cfg),
                configured: missing.is_empty(),
                has_feedback: cfg.state_topic.as_deref().is_some_and(|t| !t.is_empty()),
                missing,
                state: state.devices.state_of(d.id),
                last_command: devices::last_command(&state.db, d.id).await?,
                pending_command: state.devices.pending_command(d.id),
            });
        }
    }
    Ok(Json(out))
}

pub async fn device_commands(
    State(state): State<AppState>,
    Viewer(_): Viewer,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<Vec<CommandRecord>>> {
    Ok(Json(devices::list_commands(&state.db, id, 50).await?))
}

#[derive(Debug, Deserialize)]
pub struct CommandInput {
    pub command: DeviceCommand,
    #[serde(default)]
    pub value: Option<f64>,
}

pub async fn send_command(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(input): ApiJson<CommandInput>,
) -> AppResult<(StatusCode, Json<CommandRecord>)> {
    let record = state
        .devices
        .send_command(
            &state,
            id,
            input.command,
            input.value,
            &format!("user:{}", user.username),
        )
        .await?;
    Ok((StatusCode::ACCEPTED, Json(record)))
}

#[derive(Debug, Deserialize)]
pub struct ShutterGroupInput {
    pub command: ShutterCommand,
    #[serde(default)]
    pub value: Option<f64>,
    /// Volets visés (absent : tous les volets activés).
    #[serde(default)]
    pub device_ids: Option<Vec<Uuid>>,
}

pub async fn send_shutter_group_command(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<ShutterGroupInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let results = state
        .devices
        .send_shutter_group(
            &state,
            input.command,
            input.value,
            input.device_ids.as_deref(),
            &format!("user:{}", user.username),
        )
        .await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "results": results }))))
}

pub async fn house_mode(State(state): State<AppState>, Viewer(_): Viewer) -> Json<HouseState> {
    Json(state.house.get())
}

#[derive(Debug, Deserialize)]
pub struct HouseModeInput {
    pub mode: HouseMode,
}

pub async fn set_house_mode(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<HouseModeInput>,
) -> AppResult<Json<HouseState>> {
    Ok(Json(
        house::set_mode(&state, input.mode, &format!("user:{}", user.username)).await?,
    ))
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub server_time: DateTime<Utc>,
    pub house: HouseState,
    pub sensors: Vec<SensorView>,
    pub mqtt: MqttStatus,
    pub cameras: Vec<CameraView>,
    pub weather: WeatherResponse,
    pub energy_configured: bool,
    pub active_alerts: Vec<AlertRecord>,
    pub active_alert_count: usize,
    pub recent_events: Vec<EventRecord>,
    pub gateway: GatewayStatus,
}

pub async fn overview(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<Overview>> {
    let now = Utc::now();
    let active = alerts::list_alerts(&state.db, "active", 200, 0).await?;
    let recent = events::list_events(
        &state.db,
        &EventFilter {
            min_severity: Some("info".into()),
            limit: Some(10),
            ..EventFilter::default()
        },
    )
    .await?;
    let cameras = cameras::list_cameras(&state.db)
        .await?
        .iter()
        .map(|c| cameras::to_view(c, state.cameras.status(c.id), false, false))
        .collect();
    let mut active_alerts = active.items;
    let active_alert_count = active_alerts.len();
    active_alerts.truncate(8);
    Ok(Json(Overview {
        server_time: now,
        house: state.house.get(),
        sensors: state.sensors.views(now),
        mqtt: state.mqtt.status(),
        cameras,
        weather: weather_response(&state),
        energy_configured: state.settings.get().energy.roles.is_configured(),
        active_alerts,
        active_alert_count,
        recent_events: recent.items,
        gateway: state.cameras.gateway(),
    }))
}

#[derive(Debug, Serialize)]
pub struct SystemHealth {
    pub version: &'static str,
    pub server_time: DateTime<Utc>,
    pub started_at: DateTime<Utc>,
    pub uptime_seconds: i64,
    pub database: Value,
    pub mqtt: MqttStatus,
    pub persistence: PersistStatsView,
    pub events_dropped: u64,
    pub gateway: GatewayStatus,
    pub cameras: Vec<Value>,
    pub sensors: Vec<Value>,
    pub weather: Value,
    pub recent_errors: Vec<EventRecord>,
    pub websocket_clients: usize,
    pub subscriptions: Vec<String>,
}

pub async fn system_health(State(state): State<AppState>, Viewer(_): Viewer) -> AppResult<Json<SystemHealth>> {
    let now = Utc::now();
    let database = match storage::ping(&state.db).await {
        Ok(latency) => {
            json!({ "status": "ok", "latency_ms": latency.as_secs_f64() * 1000.0, "pool_size": state.db.size(), "idle": state.db.num_idle() })
        }
        Err(e) => json!({ "status": "error", "error": e }),
    };
    let recent_errors = events::list_events(
        &state.db,
        &EventFilter {
            min_severity: Some("error".into()),
            limit: Some(15),
            ..EventFilter::default()
        },
    )
    .await
    .map(|p| p.items)
    .unwrap_or_default();
    let cameras = cameras::list_cameras(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "enabled": c.enabled, "path": c.path_name, "status": state.cameras.status(c.id) }))
        .collect();
    let sensors = state
        .sensors
        .views(now)
        .into_iter()
        .map(|s| {
            json!({
                "device_id": s.device_id, "name": s.name, "room_name": s.room_name, "health": s.health,
                "last_update": s.last_update, "age_seconds": s.age_seconds,
                "bindings": s.bindings.iter().map(|b| json!({
                    "topic": b.filter, "last_message_at": b.stats.last_message_at, "message_count": b.stats.message_count,
                    "error_count": b.stats.error_count, "last_error": b.stats.last_error
                })).collect::<Vec<_>>()
            })
        })
        .collect();
    let w = state.settings.get().weather;
    let mqtt = state.mqtt.status();
    let subscriptions: BTreeSet<String> = mqtt.subscriptions.iter().cloned().collect();
    Ok(Json(SystemHealth {
        version: crate::VERSION,
        server_time: now,
        started_at: state.started_at,
        uptime_seconds: (now - state.started_at).num_seconds(),
        database,
        mqtt,
        persistence: state.persister.stats(),
        events_dropped: state.events.dropped(),
        gateway: state.cameras.gateway(),
        cameras,
        sensors,
        weather: json!({
            "enabled": w.enabled,
            "configured": w.latitude.is_some(),
            "fetched_at": state.weather.snapshot().map(|s| s.fetched_at),
            "status": state.weather.status(),
        }),
        recent_errors,
        websocket_clients: state.hub.subscriber_count(),
        subscriptions: subscriptions.into_iter().collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let now = Utc::now();
        let (from, to) = resolve_range(Some("7d"), None, None, now).unwrap();
        assert_eq!(to, now);
        assert_eq!((to - from).num_days(), 7);
        assert!(resolve_range(Some("2w"), None, None, now).is_err());
        assert!(resolve_range(None, Some(now), Some(now - Duration::hours(1)), now).is_err());
        assert!(resolve_range(None, Some(now - Duration::days(4000)), None, now).is_err());
    }
}
