//! Tests d'intégration : API HTTP, persistance PostgreSQL, permissions,
//! pipeline MQTT simulé. Nécessitent `DATABASE_URL` (une base de test est
//! créée par test via `sqlx::test`). Aucun équipement physique n'est contacté :
//! les commandes passent par `RecordingPublisher`.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use chrono::Utc;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use smart_home::{
    alerts, api, auth,
    config::AppConfig,
    devices::RecordingPublisher,
    events::{self, Category},
    mqtt::{self, InboundMessage, MqttState},
    pollen::{self, PollenData, PollenDay, PollenLevels},
    seed,
    sensors::{SensorHealth, processor},
    settings::{Section, SettingsStore},
    state::{AppState, Receivers, StateOptions},
    storage::persister,
    weather::{SolarPlane, WeatherData, WeatherProvider},
};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

const ADMIN_PASSWORD: &str = "admin-password-for-tests";
const VIEWER_PASSWORD: &str = "viewer-password-for-tests";

struct OfflineWeather;

impl WeatherProvider for OfflineWeather {
    fn id(&self) -> &'static str {
        "test"
    }
    fn attribution(&self) -> &'static str {
        "test"
    }
    fn fetch(&self, _: f64, _: f64, _: SolarPlane) -> BoxFuture<'_, Result<WeatherData, String>> {
        Box::pin(async { Err("fournisseur de test hors ligne".to_string()) })
    }
}

fn test_config(extra: &[(&str, &str)]) -> AppConfig {
    let mut vars: Vec<(String, String)> = vec![
        ("DATABASE_URL".into(), "postgres://test".into()),
        ("APP_SECRET_KEY".into(), "cle-de-test-0123456789-abcdefghijkl".into()),
        ("ALLOWED_NETWORKS".into(), "192.168.1.0/24".into()),
        ("MEDIAMTX_ENABLED".into(), "false".into()),
        ("ADMIN_USERNAME".into(), "admin".into()),
        ("ADMIN_INITIAL_PASSWORD".into(), ADMIN_PASSWORD.into()),
        ("MQTT_HOST".into(), "192.168.1.171".into()),
        ("MQTT_USERNAME".into(), "ha-mqtt".into()),
        // Un dossier par test : la synchronisation efface les copies inconnues de sa base.
        (
            "SAVED_VIDEOS_DIR".into(),
            std::env::temp_dir()
                .join(format!("shd-test-videos-{}", Uuid::new_v4()))
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    for (k, v) in extra {
        vars.retain(|(key, _)| key != k);
        vars.push((k.to_string(), v.to_string()));
    }
    AppConfig::from_lookup(|k| vars.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone())).unwrap()
}

struct TestApp {
    state: AppState,
    router: Router,
    publisher: Arc<RecordingPublisher>,
    receivers: Option<Receivers>,
}

async fn setup_with(pool: PgPool, extra: &[(&str, &str)]) -> TestApp {
    let config = test_config(extra);
    auth::bootstrap_admin(&pool, &config).await.unwrap();
    auth::create_user(
        &pool,
        auth::NewUser {
            username: "lecteur".into(),
            password: VIEWER_PASSWORD.into(),
            role: "viewer".into(),
        },
    )
    .await
    .unwrap();
    let publisher = Arc::new(RecordingPublisher::default());
    let (state, receivers) = AppState::build(
        config,
        pool,
        StateOptions {
            publisher: Some(publisher.clone()),
            weather_provider: Some(Arc::new(OfflineWeather)),
            disable_gateway: true,
        },
    )
    .await
    .unwrap();
    let router = api::router(state.clone());
    TestApp {
        state,
        router,
        publisher,
        receivers: Some(receivers),
    }
}

async fn setup(pool: PgPool) -> TestApp {
    setup_with(pool, &[]).await
}

impl TestApp {
    async fn call(
        &self,
        method: Method,
        uri: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value, Option<String>) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "dashboard.local");
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let set_cookie = resp
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().to_string());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        (status, value, set_cookie)
    }

    async fn login(&self, username: &str, password: &str) -> String {
        let (status, _, cookie) = self
            .call(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({"username": username, "password": password})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "connexion de {username}");
        cookie.unwrap().split(';').next().unwrap().to_string()
    }

    /// Requête du pont Matter (jeton dans l'en-tête `Authorization`).
    async fn bridge(&self, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "dashboard.local");
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn admin(&self) -> String {
        self.login("admin", ADMIN_PASSWORD).await
    }

    async fn viewer(&self) -> String {
        self.login("lecteur", VIEWER_PASSWORD).await
    }

    fn spawn_persister(&mut self) -> CancellationToken {
        let receivers = self.receivers.take().unwrap();
        let token = CancellationToken::new();
        tokio::spawn(persister::run_persister(
            self.state.db.clone(),
            receivers.measurements,
            self.state.persister.stats_handle(),
            self.state.events.clone(),
            token.clone(),
        ));
        tokio::spawn(events::run_event_writer(
            self.state.db.clone(),
            receivers.events,
            token.clone(),
        ));
        token
    }

    async fn create_sensor(&self, cookie: &str, topic: &str, decoder: Value) -> Uuid {
        let (s, device, _) = self
            .call(
                Method::POST,
                "/api/devices",
                Some(cookie),
                Some(json!({"name": "Capteur test", "kind": "sensor"})),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{device}");
        let id: Uuid = device["id"].as_str().unwrap().parse().unwrap();
        let (s, body, _) = self
            .call(
                Method::POST,
                &format!("/api/devices/{id}/bindings"),
                Some(cookie),
                Some(json!({"topic": topic, "decoder": decoder, "stale_after_seconds": 600})),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        id
    }
}

fn inbound(topic: &str, payload: &str, retained: bool) -> InboundMessage {
    InboundMessage {
        topic: topic.into(),
        payload: payload.as_bytes().to_vec(),
        retained,
        qos: 0,
        received_at: Utc::now(),
    }
}

async fn wait_until<F: Fn() -> bool>(f: F) {
    for _ in 0..100 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn health_and_readiness(pool: PgPool) {
    let app = setup(pool).await;
    let (s, body, _) = app.call(Method::GET, "/health", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    let (s, body, _) = app.call(Method::GET, "/ready", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["checks"]["database"], "ok");
}

#[sqlx::test(migrations = "./migrations")]
async fn protected_routes_require_authentication(pool: PgPool) {
    let app = setup(pool).await;
    for uri in [
        "/api/sensors",
        "/api/overview",
        "/api/cameras",
        "/api/events",
        "/api/system/health",
    ] {
        let (s, body, _) = app.call(Method::GET, uri, None, None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(body["error"]["code"], "unauthorized");
    }
    let (s, _, _) = app.call(Method::GET, "/api/auth/media", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "flux vidéo protégés");
}

#[sqlx::test(migrations = "./migrations")]
async fn anonymous_read_mode_is_read_only(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"anonymous_read": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app.call(Method::GET, "/api/sensors", None, None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app
        .call(Method::POST, "/api/rooms", None, Some(json!({"name": "Garage"})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn login_logout_and_session_revocation(pool: PgPool) {
    let app = setup(pool).await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "mauvais"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "invalid_credentials");

    let (s, body, cookie) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["user"]["role"], "admin");
    let raw_cookie = cookie.unwrap();
    assert!(raw_cookie.contains("HttpOnly") && raw_cookie.contains("SameSite=Strict"));
    let cookie = raw_cookie.split(';').next().unwrap().to_string();

    let token = cookie.split('=').nth(1).unwrap();
    let stored: String = sqlx::query_scalar("SELECT token_hash FROM sessions LIMIT 1")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_ne!(stored, token, "le jeton n'est jamais stocké en clair");

    let (s, me, _) = app.call(Method::GET, "/api/auth/me", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["user"]["username"], "admin");

    let (s, _, _) = app.call(Method::POST, "/api/auth/logout", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app.call(Method::GET, "/api/sensors", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "session révoquée");
}

#[sqlx::test(migrations = "./migrations")]
async fn repeated_login_failures_are_throttled(pool: PgPool) {
    let app = setup(pool).await;
    for _ in 0..5 {
        let (s, _, _) = app
            .call(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({"username": "admin", "password": "faux"})),
            )
            .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrations = "./migrations")]
async fn viewers_cannot_modify_configuration(pool: PgPool) {
    let app = setup(pool).await;
    let viewer = app.viewer().await;
    let admin = app.admin().await;
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&viewer),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/general", Some(&viewer), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/diagnostics", Some(&viewer), None)
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "les payloads MQTT sont réservés aux administrateurs"
    );
    let (s, room, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(room["name"], "Garage");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "nom de pièce unique");
}

#[sqlx::test(migrations = "./migrations")]
async fn cross_origin_mutations_are_rejected(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/rooms")
        .header(header::HOST, "dashboard.local")
        .header(header::ORIGIN, "http://malveillant.example")
        .header(header::COOKIE, &admin)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"name": "Piège"}).to_string()))
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_errors_are_reported_per_field(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (_, device, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "X", "kind": "sensor"})),
        )
        .await;
    let id = device["id"].as_str().unwrap();
    let (s, body, _) = app
        .call(
            Method::POST,
            &format!("/api/devices/{id}/bindings"),
            Some(&admin),
            Some(json!({"topic": "a/#/b", "decoder": {"format": "json", "fields": []}, "stale_after_seconds": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert!(
        fields.contains(&"topic") && fields.contains(&"decoder.fields") && fields.contains(&"stale_after_seconds"),
        "{fields:?}"
    );
    let (s, body, _) = app
        .call(Method::POST, "/api/devices", Some(&admin), Some(json!({"name": "X"})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_credentials_are_never_exposed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    for url in [
        "rtsp://127.0.0.1/stream",
        "rtsp://169.254.169.254/x",
        "rtsp://10.1.2.3/x",
        "http://192.168.1.196/x",
    ] {
        let (s, _, _) = app
            .call(
                Method::POST,
                "/api/cameras",
                Some(&admin),
                Some(json!({"name": "C", "stream_url": url})),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{url} doit être refusée");
    }
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://admin:SuperSecret42@192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    assert_eq!(cam["stream_url"], "rtsp://192.168.1.196:554/stream1");
    assert_eq!(cam["has_credentials"], true);
    assert!(!cam.to_string().contains("SuperSecret42"));

    let stored: String = sqlx::query_scalar("SELECT stream_url FROM cameras")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(!stored.contains("SuperSecret42"));
    let ciphertext: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM secrets")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&ciphertext).contains("SuperSecret42"),
        "secret chiffré en base"
    );

    let (s, list, _) = app.call(Method::GET, "/api/cameras", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(list[0].get("stream_url").is_none(), "pas d'URL pour les lecteurs");
    assert!(list[0]["path_name"].as_str().unwrap().starts_with("cam-"));
    let (s, _, _) = app.call(Method::GET, "/api/auth/media", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = "./migrations")]
async fn measurements_flow_from_mqtt_to_history(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/salon",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await;

    processor::process_message(
        &app.state,
        inbound("maison/salon", r#"{"temperature":21.7,"humidity":48}"#, false),
    )
    .await;
    let state = app.state.clone();
    wait_until(|| state.persister.stats().persisted >= 2).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(device)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(count, 2);

    let (s, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    let sensor = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["device_id"] == device.to_string())
        .unwrap();
    assert_eq!(sensor["health"], "ok");
    let temp = sensor["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "temperature")
        .unwrap();
    assert_eq!(temp["value"], 21.7);
    assert_eq!(temp["unit"], "°C");

    let (s, history, _) = app
        .call(
            Method::GET,
            &format!("/api/measurements/history?kind=temperature&range=24h&device_ids={device}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{history}");
    assert_eq!(history["bucket_seconds"], 300);
    assert_eq!(history["series"][0]["points"][0]["avg"], 21.7);

    // Message retenu sans horodatage : affiché mais non historisé (date inconnue).
    let other = app
        .create_sensor(
            &admin,
            "maison/cave",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    processor::process_message(&app.state, inbound("maison/cave", "12.5", true)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(other)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(app.state.sensors.current(other, "temperature").unwrap().value, 12.5);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn invalid_payloads_are_flagged_and_diagnosed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/bureau",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    processor::process_message(
        &app.state,
        inbound("maison/bureau", r#"{"password":"secret","t":20}"#, false),
    )
    .await;
    let view = app.state.sensors.view(device, Utc::now()).unwrap();
    assert_eq!(view.health, SensorHealth::Invalid);
    assert_eq!(view.bindings[0].stats.error_count, 1);

    let (s, diag, _) = app.call(Method::GET, "/api/mqtt/diagnostics", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    let entry = &diag["recent"][0];
    assert_eq!(entry["topic"], "maison/bureau");
    assert_eq!(entry["payload_kind"], "json");
    assert_eq!(entry["results"][0]["status"], "error");
    assert!(
        !entry["payload_preview"].as_str().unwrap().contains("secret"),
        "valeur sensible masquée"
    );

    // Un topic sans liaison reste visible dans le diagnostic.
    processor::process_message(&app.state, inbound("inconnu/topic", "online", false)).await;
    let (_, diag, _) = app
        .call(Method::GET, "/api/mqtt/diagnostics?topic=inconnu", Some(&admin), None)
        .await;
    assert_eq!(diag["topics"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_explorer_tree_history_listening_and_publish(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topics", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "explorateur réservé aux administrateurs");

    processor::process_message(
        &app.state,
        inbound("zigbee2mqtt/salon", r#"{"temperature":21.5}"#, true),
    )
    .await;
    processor::process_message(&app.state, inbound("zigbee2mqtt/cave", "12.5", false)).await;
    let (s, tree, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topics", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(tree["full"], true);
    assert_eq!(tree["publish_enabled"], false);
    assert_eq!(tree["listening_until"], Value::Null);
    assert_eq!(tree["topics"].as_array().unwrap().len(), 2);
    assert_eq!(tree["topics"][1]["topic"], "zigbee2mqtt/salon");
    assert_eq!(tree["topics"][1]["retained"], true);
    let rev = tree["rev"].as_u64().unwrap();

    processor::process_message(
        &app.state,
        inbound("zigbee2mqtt/salon", r#"{"temperature":21.7}"#, false),
    )
    .await;
    let (_, delta, _) = app
        .call(
            Method::GET,
            &format!("/api/mqtt/explorer/topics?since={rev}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(delta["full"], false);
    assert_eq!(
        delta["topics"].as_array().unwrap().len(),
        1,
        "seul le topic modifié : {delta}"
    );
    assert_eq!(delta["topics"][0]["message_count"], 2);

    let (s, detail, _) = app
        .call(
            Method::GET,
            "/api/mqtt/explorer/topic?topic=zigbee2mqtt%2Fsalon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(detail["history"].as_array().unwrap().len(), 2);
    assert_eq!(detail["history"][0]["payload_preview"], r#"{"temperature":21.7}"#);
    assert_eq!(detail["last"]["suggestions"][0]["path"], "temperature");
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topic?topic=absent", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Écoute de tous les topics le temps de l'exploration.
    let (s, listen, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/explorer/listen",
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(listen["listening_until"].is_string());
    let filters = mqtt::desired_filters(&app.state);
    assert!(filters.contains("#") && filters.contains("$SYS/#"), "{filters:?}");
    app.call(
        Method::PUT,
        "/api/mqtt/explorer/listen",
        Some(&admin),
        Some(json!({"enabled": false})),
    )
    .await;
    assert!(!mqtt::desired_filters(&app.state).contains("#"));

    // Les statistiques du broker ne deviennent pas des capteurs découverts.
    processor::process_message(&app.state, inbound("$SYS/broker/uptime", "42", false)).await;
    let (_, discovery, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert!(!discovery.to_string().contains("$SYS"), "{discovery}");

    // Publication : soumise à l'autorisation des commandes MQTT.
    let publish = json!({"topic": "zigbee2mqtt/salon/set", "payload": r#"{"state":"ON"}"#, "qos": 1});
    let (s, _, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&admin), Some(publish.clone()))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/publish",
            Some(&admin),
            Some(json!({"topic": "maison/+/set", "payload": "x", "qos": 3})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["topic", "qos"]);
    let (s, body, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&viewer), Some(publish.clone()))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&admin), Some(publish))
        .await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "broker de test non connecté : {body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn last_readings_and_settings_survive_restart(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "auto", "kind": "temperature"}),
        )
        .await;
    processor::process_message(&app.state, inbound("maison/chambre", "19.25", false)).await;
    let state = app.state.clone();
    wait_until(|| state.persister.stats().persisted >= 1).await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/retention",
            Some(&admin),
            Some(json!({"raw_measurements_days": 45})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/retention",
            Some(&admin),
            Some(json!({"raw_measurements_days": 0})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    token.cancel();

    // « Redémarrage » : nouvel état construit sur la même base.
    let (restarted, _) = AppState::build(
        test_config(&[]),
        pool.clone(),
        StateOptions {
            disable_gateway: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(restarted.sensors.current(device, "temperature").unwrap().value, 19.25);
    let settings = SettingsStore::load(&pool, &test_config(&[])).await.unwrap();
    assert_eq!(settings.get().retention.raw_measurements_days, 45);
}

#[sqlx::test(migrations = "./migrations")]
async fn shutter_commands_are_protected_and_confirmed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Volet salon", "kind": "shutter",
                "capabilities": {"open": true, "close": true, "stop": true},
                "config": {
                    "command_topic": "test/volet/set",
                    "payloads": {"open": "OPEN", "close": "CLOSE", "stop": "STOP"},
                    "state_topic": "test/volet/state", "state_format": "text",
                    "state_values": {"opening": ["opening"], "closing": ["closing"], "open": ["open"], "closed": ["closed"], "stopped": ["stopped"]},
                    "min_command_interval_ms": 5000
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shutter}");
    let id = shutter["id"].as_str().unwrap();
    let uri = format!("/api/devices/{id}/commands");

    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&viewer), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commande refusée aux lecteurs");
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut : {body}");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "sent", "envoyée mais pas encore confirmée");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[("test/volet/set".to_string(), "OPEN".to_string())]
    );

    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "close"})))
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "anti-rebond");
    let (s, _, _) = app
        .call(
            Method::POST,
            &uri,
            Some(&admin),
            Some(json!({"command": "set_position", "value": 50})),
        )
        .await;
    assert!(
        s == StatusCode::CONFLICT || s == StatusCode::TOO_MANY_REQUESTS,
        "position non supportée"
    );

    // L'état réel n'est pris en compte qu'au retour d'état.
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert!(list[0]["state"].is_null());
    processor::process_message(&app.state, inbound("test/volet/state", "opening", false)).await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "opening");
}

#[sqlx::test(migrations = "./migrations")]
async fn shutter_group_commands_report_each_shutter(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let mut ids = Vec::new();
    for (name, topic, stop) in [
        ("Volet bureau", "test/bureau/set", true),
        ("Volet cuisine", "test/cuisine/set", false),
        ("Volet salon", "test/salon/set", true),
    ] {
        let (s, device, _) = app
            .call(
                Method::POST,
                "/api/devices",
                Some(&admin),
                Some(json!({
                    "name": name, "kind": "shutter", "enabled": name != "Volet salon",
                    "capabilities": {"open": true, "close": true, "stop": stop, "position": true},
                    "config": {
                        "command_topic": topic,
                        "payloads": {"open": "OPEN", "close": "CLOSE", "stop": "STOP", "position": "pos,{{position}}"}
                    }
                })),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{device}");
        ids.push(device["id"].as_str().unwrap().to_string());
    }

    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&viewer),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commande groupée refusée aux lecteurs");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    // Tous les volets activés : le refus de l'un n'empêche pas les autres envois.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "volet désactivé exclu : {body}");
    assert_eq!(results[0]["name"], "Volet bureau");
    assert_eq!(results[0]["record"]["status"], "unconfirmable");
    assert!(results[0]["error"].is_null());
    assert_eq!(results[1]["name"], "Volet cuisine");
    assert!(results[1]["record"].is_null());
    assert!(results[1]["error"].as_str().unwrap().contains("capacité"), "{body}");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[("test/bureau/set".to_string(), "STOP".to_string())]
    );

    // Sélection explicite : positionnement des seuls volets désignés.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "set_position", "value": 40, "device_ids": [ids[1]]})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["results"][0]["record"]["value"], 40.0);
    assert_eq!(
        app.publisher.published.lock().unwrap().last().unwrap(),
        &("test/cuisine/set".to_string(), "pos,40".to_string())
    );

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "open", "device_ids": [Uuid::new_v4()]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "volet inconnu : {body}");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "on"})),
        )
        .await;
    assert!(s.is_client_error(), "commande de prise refusée");
}

#[sqlx::test(migrations = "./migrations")]
async fn sun_scenarios_need_the_house_location(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let rule = json!({"name": "Volets au coucher", "min_interval_seconds": 60, "definition": {
        "trigger": {"type": "sun", "event": "sunset", "offset_minutes": 15},
        "conditions": [{"type": "daylight", "daylight": false}],
        "actions": [{"type": "log_event", "message": "Coucher du soleil"}]
    }});
    let (s, body, _) = app
        .call(Method::POST, "/api/automations", Some(&admin), Some(rule.clone()))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["fields"][0]["message"]
            .as_str()
            .unwrap()
            .contains("position de la maison"),
        "{body}"
    );

    // Position renseignée, météo désactivée : suffisant pour le soleil.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/weather",
            Some(&admin),
            Some(json!({"latitude": 48.8566, "longitude": 2.3522})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app
        .call(Method::POST, "/api/automations", Some(&admin), Some(rule))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(body["definition"]["trigger"]["offset_minutes"], 15);
}

#[sqlx::test(migrations = "./migrations")]
async fn automations_are_validated_and_emergency_stop_blocks_commands(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Invalide", "definition": {
                "trigger": {"type": "measurement", "device_id": Uuid::new_v4(), "kind": "temperature", "op": "<", "value": 17},
                "actions": []
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (_, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(
                json!({"name": "Volet", "kind": "shutter", "capabilities": {"close": true},
                        "config": {"command_topic": "test/v/set", "payloads": {"close": "CLOSE"}}}),
            ),
        )
        .await;
    let shutter_id: Uuid = shutter["id"].as_str().unwrap().parse().unwrap();
    let definition = json!({
        "trigger": {"type": "interval", "minutes": 60},
        "actions": [{"type": "device_command", "device_id": shutter_id, "command": "close"}]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Fermer", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["enabled"], false);
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/automations/{rule_id}/enabled"),
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/automations/emergency-stop",
            Some(&admin),
            Some(json!({"active": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Fermer", &def, json!({"type": "test"})).await;
    let status: String = sqlx::query_scalar("SELECT status FROM automation_runs WHERE rule_id = $1")
        .bind(rule_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "blocked");
    assert!(
        app.publisher.published.lock().unwrap().is_empty(),
        "aucune commande physique pendant l'arrêt d'urgence"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn alerts_can_be_listed_and_acknowledged(pool: PgPool) {
    let app = setup(pool).await;
    let viewer = app.viewer().await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO alerts (id, dedup_key, kind, severity, source, message, started_at, last_seen_at) VALUES ($1, 'k', 'mqtt_down', 'error', 'mqtt', 'Broker perdu', now(), now())",
    )
    .bind(id)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, page, _) = app
        .call(Method::GET, "/api/alerts?status=active", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let (s, ack, _) = app
        .call(Method::POST, &format!("/api/alerts/{id}/ack"), Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(ack["acknowledged_by"], "lecteur");
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/alerts/{}/ack", Uuid::new_v4()),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn events_are_paginated_and_filtered(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    for i in 0..3 {
        app.state
            .events
            .info(Category::Config, "test", format!("événement {i}"));
    }
    app.state.events.warn(Category::Mqtt, "test", "avertissement");
    let db = app.state.db.clone();
    for _ in 0..50 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE source = 'test'")
            .fetch_one(&db)
            .await
            .unwrap();
        if n >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (s, page, _) = app
        .call(Method::GET, "/api/events?category=config&limit=2", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], true);
    let (_, page, _) = app
        .call(
            Method::GET,
            "/api/events?min_severity=warning&search=avert",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let (s, _, _) = app
        .call(Method::GET, "/api/events?category=inconnue", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn sql_errors_are_retained_and_reported(pool: PgPool) {
    let app = setup(pool).await;
    // Base injoignable : l'écriture échoue, les mesures restent en attente.
    let broken = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(500))
        .connect_lazy("postgres://user:pwd@127.0.0.1:1/none")
        .unwrap();
    let (persister, rx) = smart_home::storage::persister::Persister::new();
    let token = CancellationToken::new();
    tokio::spawn(persister::run_persister(
        broken,
        rx,
        persister.stats_handle(),
        app.state.events.clone(),
        token.clone(),
    ));
    persister.enqueue(persister::MeasurementRow {
        device_id: Uuid::new_v4(),
        kind: "temperature".into(),
        ts: Utc::now(),
        value: 20.0,
        unit: "°C".into(),
        binding_id: None,
        received_at: Utc::now(),
    });
    wait_until(|| persister.stats().consecutive_failures > 0).await;
    let stats = persister.stats();
    assert!(!stats.healthy);
    assert_eq!(stats.persisted, 0, "aucune mesure n'est déclarée enregistrée");
    assert_eq!(stats.pending, 1, "la mesure est conservée pour un nouvel essai");
    assert!(stats.last_error.unwrap().contains("PostgreSQL") || stats.failed_batches > 0);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_service_reports_failures_and_retries(pool: PgPool) {
    let mut app = setup_with(pool, &[("MQTT_USERNAME", "")]).await;
    app.state
        .settings
        .modify(&app.state.db, Section::Mqtt, |s| {
            s.mqtt.host = "127.0.0.1".into();
            s.mqtt.port = 1;
            s.mqtt.username = None;
            s.mqtt.reconnect_min_seconds = 1;
            s.mqtt.reconnect_max_seconds = 2;
        })
        .await
        .unwrap();
    let receivers = app.receivers.take().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let token = CancellationToken::new();
    tokio::spawn(mqtt::run_mqtt_service(
        app.state.clone(),
        receivers.mqtt_control,
        tx,
        token.clone(),
    ));
    let state = app.state.clone();
    wait_until(|| state.mqtt.status().reconnect_attempts >= 2).await;
    let status = app.state.mqtt.status();
    assert_eq!(status.broker.as_deref(), Some("127.0.0.1:1"));
    assert!(
        matches!(status.state, MqttState::Disconnected | MqttState::Connecting),
        "{:?}",
        status.state
    );
    assert!(status.reconnect_attempts >= 2, "reconnexions automatiques");
    assert!(status.last_error.is_some());
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_without_password_is_not_attempted(pool: PgPool) {
    let mut app = setup(pool).await;
    let receivers = app.receivers.take().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let token = CancellationToken::new();
    tokio::spawn(mqtt::run_mqtt_service(
        app.state.clone(),
        receivers.mqtt_control,
        tx,
        token.clone(),
    ));
    let state = app.state.clone();
    wait_until(|| state.mqtt.status().state == MqttState::NotConfigured && state.mqtt.status().detail.is_some()).await;
    let status = app.state.mqtt.status();
    assert_eq!(status.state, MqttState::NotConfigured);
    assert!(status.detail.unwrap().contains("MQTT_PASSWORD"));
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_test_accepts_the_env_host_outside_allowed_networks(pool: PgPool) {
    // Broker intégré : MQTT_HOST désigne une adresse hors ALLOWED_NETWORKS
    // (réseau Docker), ici la boucle locale.
    let app = setup_with(pool, &[("MQTT_HOST", "127.0.0.1")]).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "host": "127.0.0.1", "port": 1, "password": "secret" })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false, "connexion tentée sur un port fermé : {body}");

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "host": "127.0.0.2", "port": 1, "password": "secret" })),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "autre hôte toujours contrôlé : {body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn integrated_broker_files_follow_the_mode_and_accounts(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("shd-test-broker-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = setup_with(
        pool,
        &[
            ("MQTT_BROKER_CONFIG_DIR", dir.to_str().unwrap()),
            ("MQTT_PASSWORD", "mot de:passe externe"),
        ],
    )
    .await;
    let admin = app.admin().await;
    let passwd = dir.join("passwd");
    let bridge = dir.join("bridge.conf");
    let mqtt_settings = |mode: &str, host: &str| {
        let mut value = serde_json::to_value(app.state.settings.get().mqtt).unwrap();
        value["mode"] = json!(mode);
        value["host"] = json!(host);
        value
    };

    // Mode externe (par défaut) : rien pour le conteneur Mosquitto.
    mqtt::broker::sync(&app.state).await.unwrap();
    assert!(!passwd.exists());

    // Mode interne : compte du tableau de bord, puis celui d'un module.
    let internal = mqtt_settings("internal", "");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(internal))
        .await;
    assert_eq!(s, StatusCode::OK, "hôte facultatif en mode interne : {body}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            Some(json!({ "password": "secret-module" })),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let content = std::fs::read_to_string(&passwd).unwrap();
    assert!(content.starts_with("smart-home-dashboard:$7$1000$"), "{content}");
    assert!(content.contains("\nshelly-salon:$7$1000$"), "{content}");
    assert!(!content.contains("secret-module"), "empreintes uniquement");
    assert!(!bridge.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&passwd).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "lisible par le groupe du conteneur Mosquitto");
    }

    let (s, body, _) = app
        .call(Method::GET, "/api/mqtt/broker/accounts", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body[0]["username"], "shelly-salon");
    assert!(body[0].get("password_hash").is_none(), "{body}");

    for (username, password) in [
        ("smart-home-dashboard", "assez long"),
        ("avec espace", "assez long"),
        ("module", "court"),
    ] {
        let (s, body, _) = app
            .call(
                Method::PUT,
                &format!("/api/mqtt/broker/accounts/{}", username.replace(' ', "%20")),
                Some(&admin),
                Some(json!({ "password": password })),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{username} : {body}");
    }
    let viewer = app.viewer().await;
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/broker/accounts", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Le tableau de bord joint le broker intégré avec son compte généré.
    let cfg = mqtt::effective_config(&app.state).await;
    assert_eq!(cfg.broker(), "mosquitto:1883");
    assert_eq!(cfg.username.as_deref(), Some("smart-home-dashboard"));
    assert!(cfg.readiness().is_ok(), "{:?}", cfg.readiness());
    let again = mqtt::effective_config(&app.state).await;
    assert_eq!(
        cfg.password.as_ref().map(|p| p.expose().to_string()),
        again.password.as_ref().map(|p| p.expose().to_string()),
        "mot de passe généré une seule fois"
    );

    // Mode mixte : pont vers le broker existant, hôte obligatoire.
    let without_host = mqtt_settings("mixed", "");
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(without_host))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let mixed = mqtt_settings("mixed", "192.168.1.171");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(mixed))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    mqtt::broker::sync(&app.state).await.unwrap();
    let conf = std::fs::read_to_string(&bridge).unwrap();
    assert!(conf.contains("\naddress 192.168.1.171:1883\n"), "{conf}");
    assert!(conf.contains("\nremote_username ha-mqtt\nremote_password mot de:passe externe\n"));
    assert!(mqtt::desired_filters(&app.state).contains("$SYS/broker/connection/smart-home-dashboard-bridge/state"));
    assert_eq!(
        mqtt::effective_config(&app.state).await.bridge_state_topic.as_deref(),
        Some("$SYS/broker/connection/smart-home-dashboard-bridge/state")
    );

    // Suppression du compte, puis retour au mode externe.
    let (s, _, _) = app
        .call(
            Method::DELETE,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!std::fs::read_to_string(&passwd).unwrap().contains("shelly-salon"));
    let (s, _, _) = app
        .call(
            Method::DELETE,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let external = mqtt_settings("external", "192.168.1.171");
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(external))
        .await;
    assert_eq!(s, StatusCode::OK);
    mqtt::broker::sync(&app.state).await.unwrap();
    assert!(!passwd.exists() && !bridge.exists(), "broker arrêté en mode externe");
    assert_eq!(mqtt::effective_config(&app.state).await.broker(), "192.168.1.171:1883");
    let _ = std::fs::remove_dir_all(&dir);
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_test_of_the_integrated_broker_requires_docker(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "internal": true })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false);
    assert!(
        body["message"].as_str().unwrap().contains("MQTT_BROKER_CONFIG_DIR"),
        "{body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn initial_seed_is_applied_once(pool: PgPool) {
    let seed_path = concat!(env!("CARGO_MANIFEST_DIR"), "/seed/initial-setup.json");
    let app = setup_with(pool, &[("SEED_FILE", seed_path)]).await;
    seed::apply_if_needed(&app.state).await.unwrap();
    seed::apply_if_needed(&app.state).await.unwrap();
    let rooms: i64 = sqlx::query_scalar("SELECT count(*) FROM rooms")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let bindings: Vec<String> = sqlx::query_scalar("SELECT topic FROM mqtt_bindings ORDER BY topic")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let camera: String = sqlx::query_scalar("SELECT stream_url FROM cameras")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(rooms, 3);
    assert_eq!(
        bindings,
        vec!["ShellyHTG3/chambre/jumeaux", "ShellyHTG3/extérieur", "ShellyHTG3/salon"]
    );
    assert_eq!(camera, "rtsp://192.168.1.196:554/stream1");
    assert!(
        app.state
            .sensors
            .subscription_filters()
            .contains(&"ShellyHTG3/extérieur/#".to_string())
    );
    assert_eq!(app.state.settings.get().mqtt.discovery_filters, vec!["ShellyHTG3/#"]);
    let outdoor: String = sqlx::query_scalar("SELECT name FROM devices WHERE id = $1")
        .bind(app.state.settings.get().general.outdoor_device_id.unwrap())
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(outdoor, "Capteur extérieur");
}

#[sqlx::test(migrations = "./migrations")]
async fn measurement_alert_rules_and_daily_extremes(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    for (offset, value) in [(90, 18.4), (60, 21.9), (30, 19.0)] {
        sqlx::query(
            "INSERT INTO measurements (device_id, kind, ts, value, unit)
             VALUES ($1, 'temperature', now() - make_interval(secs => $2), $3, '°C')",
        )
        .bind(device)
        .bind(f64::from(offset))
        .bind(value)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let (s, body, _) = app
        .call(
            Method::GET,
            &format!("/api/measurements/extremes?kind=temperature&period=24h&device_ids={device}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["min"], 18.4);
    assert_eq!(body["items"][0]["max"], 21.9);
    assert_eq!(body["items"][0]["count"], 3);
    let (s, _, _) = app
        .call(
            Method::GET,
            "/api/measurements/extremes?kind=temperature&period=1w",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/alert-rules",
            Some(&admin),
            Some(
                json!({"name": "Batterie faible", "kind": "measurement_low", "measurement_kind": "battery",
                        "threshold": 20, "hysteresis": 5, "delay_seconds": 0}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["measurement_kind"], "battery");
    assert_eq!(rule["hysteresis"], 5.0);
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/alert-rules",
            Some(&admin),
            Some(json!({"name": "Incomplète", "kind": "measurement_high", "threshold": 70})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.to_string().contains("measurement_kind"), "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn push_channel_is_validated_and_token_never_exposed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let push = |server: &str| {
        json!({"ui_enabled": true, "ui_min_severity": "warning", "email_enabled": false,
               "push": {"enabled": true, "provider": "ntfy", "server_url": server, "topic": "maison", "min_severity": "warning"}})
    };
    // Adresse privée hors ALLOWED_NETWORKS (réseau Docker) : refusée.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(push("http://172.18.0.5")),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("push.server_url"));
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(push("http://192.168.1.20:8080")),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/notifications/push-token",
            Some(&viewer),
            Some(json!({"token": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/notifications/push-token",
            Some(&admin),
            Some(json!({"token": "tk_tres_secret"})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["push_token_set"], true);
    assert!(!settings.to_string().contains("tk_tres_secret"));

    // Brouillon incomplet : erreurs par champ, aucun envoi.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/notifications/test",
            Some(&admin),
            Some(json!({"push": {"provider": "telegram"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.to_string().contains("push.chat_id"), "{body}");

    let (s, _, _) = app
        .call(Method::DELETE, "/api/notifications/push-token", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["push_token_set"], false);
}

/// Appel du crochet de fin de morceau, comme le fait la passerelle vidéo.
async fn segment_hook(app: &TestApp, query: &str, token: Option<&str>) -> StatusCode {
    let mut req = Request::builder()
        .uri(format!("/api/internal/recording-segments?{query}"))
        .header(header::HOST, "mediamtx");
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = app
        .router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    resp.status()
}

#[sqlx::test(migrations = "./migrations")]
async fn pre_recording_hook_keeps_only_segments_of_recordings(pool: PgPool) {
    let app = setup(pool).await;
    // Enregistrement de 30 s, pré-enregistrement compris.
    let started = Utc::now() - chrono::Duration::seconds(120);
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', $2, $3, 'completed', 'Mouvement', 'test')",
    )
    .bind(Uuid::new_v4())
    .bind(started)
    .bind(started + chrono::Duration::seconds(30))
    .execute(&app.state.db)
    .await
    .unwrap();
    let t = started.timestamp();
    let token = smart_home::cameras::mediamtx::hook_token(app.state.config.secret_key.expose());
    let good = Some(token.as_str());
    let query = |end: i64| format!("path=cam-abc-pre&end={end}&duration=4.016");

    assert_eq!(segment_hook(&app, &query(t + 2), good).await, StatusCode::OK, "début");
    assert_eq!(segment_hook(&app, &query(t + 20), good).await, StatusCode::OK);
    assert_eq!(
        segment_hook(&app, &query(t - 5), good).await,
        StatusCode::NOT_FOUND,
        "avant"
    );
    assert_eq!(
        segment_hook(&app, &query(t + 40), good).await,
        StatusCode::NOT_FOUND,
        "après"
    );
    assert_eq!(
        segment_hook(&app, "path=cam-xyz-pre&end=0", good).await,
        StatusCode::NOT_FOUND,
        "autre caméra"
    );
    assert_eq!(
        segment_hook(&app, &query(t + 20).replace("-pre", ""), good).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        segment_hook(&app, &query(t + 20), Some("jeton-faux")).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(segment_hook(&app, &query(t + 20), None).await, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn recordings_require_activation_and_a_gateway(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let id = cam["id"].as_str().unwrap().to_string();
    assert!(cam["status"]["recording_until"].is_null());

    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{id}/record"),
            Some(&admin),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "enregistrement désactivé par défaut");
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/cameras",
            Some(&admin),
            Some(
                json!({"layout": "auto", "max_simultaneous_streams": 4, "recording_enabled": true,
                        "recording_retention_days": 7, "recording_default_seconds": 60}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{id}/record"),
            Some(&admin),
            Some(json!({"seconds": 30})),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );
    let (s, list, _) = app.call(Method::GET, "/api/recordings", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 0);

    // Relecture : session requise, enregistrement existant, passerelle active.
    let started = Utc::now() - chrono::Duration::seconds(120);
    let recording = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', $2, $3, 'completed', 'Mouvement', 'test')",
    )
    .bind(recording)
    .bind(started)
    .bind(started + chrono::Duration::seconds(30))
    .execute(&app.state.db)
    .await
    .unwrap();
    let video = format!("/api/recordings/{recording}/video");
    let (s, _, _) = app.call(Method::GET, &video, None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/recordings/{}/video", Uuid::new_v4()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = app.call(Method::GET, &video, Some(&admin), None).await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );

    // Suppression individuelle : administrateurs, enregistrement terminé.
    let viewer = app.viewer().await;
    let one = format!("/api/recordings/{recording}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/recordings/{}", Uuid::new_v4()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let running = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', now(), now() + interval '30 seconds', 'recording', 'Mouvement', 'test')",
    )
    .bind(running)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, body, _) = app
        .call(
            Method::DELETE,
            &format!("/api/recordings/{running}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, list, _) = app.call(Method::GET, "/api/recordings", Some(&admin), None).await;
    let ids: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(ids, vec![running.to_string().as_str()]);
    let (s, _, _) = app.call(Method::GET, &video, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let definition = |camera: &str| {
        json!({"name": "Vidéo sur alerte", "enabled": false, "min_interval_seconds": 60, "definition": {
            "trigger": {"type": "alert"},
            "actions": [{"type": "record_camera", "camera_id": camera, "seconds": 120}]
        }})
    };
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(definition(&id)),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(definition(&Uuid::new_v4().to_string())),
        )
        .await;
    assert_eq!(invalid["valid"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_detection_scenarios(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let create = |name: &str, onvif: bool, port: i64| json!({"name": name, "stream_url": "rtsp://192.168.1.196:554/stream1", "onvif_enabled": onvif, "onvif_port": port});
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Entrée", true, 70000)),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "onvif_port");
    let (s, onvif_cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Entrée", true, 80)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{onvif_cam}");
    assert_eq!(onvif_cam["onvif_enabled"], true);
    assert_eq!(onvif_cam["onvif_port"], 80);
    let (_, plain_cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Jardin", false, 80)),
        )
        .await;
    let (onvif_id, plain_id) = (
        onvif_cam["id"].as_str().unwrap().to_string(),
        plain_cam["id"].as_str().unwrap().to_string(),
    );

    let definition = |camera: &str| {
        json!({
            "trigger": {"type": "camera", "camera_id": camera, "event": "motion"},
            "conditions": [{"type": "camera_activity", "camera_id": camera, "detection": "person", "within_minutes": 5}],
            "actions": [{"type": "notify", "message": "Mouvement sur {camera}", "photo": {"from": "trigger"}}]
        })
    };
    let validate = |camera: &str| json!({"name": "Mouvement", "enabled": true, "min_interval_seconds": 60, "definition": definition(camera)});
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate(&onvif_id)),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate(&plain_id)),
        )
        .await;
    assert_eq!(invalid["valid"], false);
    assert!(
        invalid["errors"][0]["message"].as_str().unwrap().contains("ONVIF"),
        "{invalid}"
    );

    // Exécution : message personnalisé ; photo impossible (ONVIF désactivé) =>
    // notification envoyée sans photo, exécution partielle.
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Mouvement", "min_interval_seconds": 60, "definition": {
                "trigger": {"type": "camera", "event": "offline"},
                "actions": [{"type": "notify", "message": "Mouvement sur {camera}", "photo": {"from": "camera", "camera_id": onvif_id}}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("UPDATE cameras SET onvif_enabled = false")
        .execute(&app.state.db)
        .await
        .unwrap();
    let mut realtime = app.state.hub.subscribe();
    let def: smart_home::automation::Definition = serde_json::from_value(rule["definition"].clone()).unwrap();
    smart_home::automation::execute(
        &app.state,
        rule_id,
        "Mouvement",
        &def,
        json!({"type": "camera", "camera_id": plain_id, "camera_name": "Jardin", "event": "offline"}),
    )
    .await;
    let (status, result): (String, Value) =
        sqlx::query_as("SELECT status, result FROM automation_runs WHERE rule_id = $1")
            .bind(rule_id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(status, "partial");
    assert_eq!(result["actions"][0]["photo"], "failed", "{result}");
    let mut notified = None;
    while let Ok(text) = realtime.try_recv() {
        let msg: Value = serde_json::from_str(&text).unwrap();
        if msg["type"] == "notification" {
            notified = Some(msg["data"]["message"].clone());
        }
    }
    assert_eq!(notified, Some(json!("Mouvement sur Jardin")));
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_motion_analysis(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let camera = |extra: Value| {
        let mut body = json!({"name": "Jardin", "stream_url": "rtsp://192.168.1.196:554/stream1"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "onvif_enabled": true}))),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "motion_detection");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "motion_sensitivity": 101}))),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "motion_sensitivity");

    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "motion_sensitivity": 70}))),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    assert_eq!(cam["motion_detection"], true);
    assert_eq!(cam["motion_sensitivity"], 70);
    let id = cam["id"].as_str().unwrap().to_string();
    let (_, plain, _) = app
        .call(Method::POST, "/api/cameras", Some(&admin), Some(camera(json!({}))))
        .await;
    assert_eq!(plain["motion_detection"], false);
    assert_eq!(plain["motion_sensitivity"], 50);

    // Mouvement et photo : possibles par l'analyse de l'image ; personne : ONVIF requis.
    let validate = |event: &str| {
        json!({"name": "Jardin", "enabled": true, "min_interval_seconds": 60, "definition": {
            "trigger": {"type": "camera", "camera_id": id, "event": event},
            "actions": [{"type": "notify", "message": "{camera}", "photo": {"from": "camera", "camera_id": id}}]
        }})
    };
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate("motion")),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate("person")),
        )
        .await;
    assert_eq!(invalid["valid"], false);
    assert_eq!(invalid["errors"][0]["field"], "definition.trigger.camera_id");

    // Sans image analysée récente, la photo est refusée proprement.
    let id: Uuid = id.parse().unwrap();
    let err = smart_home::cameras::detection::snapshot(&app.state, id)
        .await
        .unwrap_err();
    assert!(err.contains("aucune image récente"), "{err}");
}

#[sqlx::test(migrations = "./migrations")]
async fn comfort_and_energy_cost_reports(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, report, _) = app.call(Method::GET, "/api/comfort", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(report["rooms"].as_array().unwrap().is_empty());
    assert!(report["reason"].as_str().unwrap().contains("extérieure"), "{report}");
    assert_eq!(report["settings"]["temperature_min"], 19.0);

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(json!({"temperature_min": 22, "temperature_max": 20})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/energy",
            Some(&admin),
            Some(json!({"tariff": {"mode": "base", "base_price": 0.2516},
                        "pv_system": {"peak_power_kw": 3, "tilt": 30, "azimuth": 0, "performance_ratio": 0.8}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, summary, _) = app.call(Method::GET, "/api/energy/summary", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(summary["tariff_mode"], "base");
    assert!(summary["cost"].is_null());
    assert!(
        summary["cost_reason"].as_str().unwrap().contains("compteur"),
        "{summary}"
    );
    assert!(summary["pv_forecast"].is_null(), "pas de météo dans les tests");
}

#[sqlx::test(migrations = "./migrations")]
async fn web_push_subscriptions_belong_to_their_account(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _, _) = app.call(Method::GET, "/api/notifications/web-push", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let viewer = app.viewer().await;
    let admin = app.admin().await;

    let (s, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{info}");
    let key = info["public_key"].as_str().unwrap().to_string();
    assert_eq!(key.len(), 87, "point P-256 non compressé en base64url");
    assert_eq!(info["enabled"], true);
    assert_eq!(info["subscriptions"], json!([]));
    let (_, again, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(again["public_key"], key, "clé VAPID unique et conservée");

    // Toute clé publique P-256 valide convient : on réutilise la clé VAPID.
    let subscription =
        |endpoint: &str| json!({"endpoint": endpoint, "keys": {"p256dh": key, "auth": "AAAAAAAAAAAAAAAAAAAAAA"}});
    let (s, created, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&viewer),
            Some(subscription("https://fcm.googleapis.com/fcm/send/lecteur")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let viewer_sub = created["id"].as_str().unwrap().to_string();

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&viewer),
            Some(json!({"endpoint": "https://192.168.1.10/push", "keys": {"p256dh": "AAAA", "auth": "x"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["endpoint", "keys.p256dh", "keys.auth"]);

    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(
        info["subscriptions"],
        json!([]),
        "chaque compte ne voit que ses appareils"
    );
    let (_, body, _) = app
        .call(Method::POST, "/api/notifications/web-push/test", Some(&admin), None)
        .await;
    assert_eq!(body["ok"], false);
    assert!(body["message"].as_str().unwrap().contains("Aucun appareil"), "{body}");

    let (s, created, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&admin),
            Some(subscription("https://updates.push.services.mozilla.com/wpush/v2/admin")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let admin_sub = created["id"].as_str().unwrap().to_string();
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/notifications/web-push/subscriptions/{admin_sub}"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "pas de suppression chez un autre compte");

    // Le même navigateur connecté à un autre compte : l'abonnement le suit.
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&admin),
            Some(subscription("https://fcm.googleapis.com/fcm/send/lecteur")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&viewer), None)
        .await;
    assert_eq!(info["subscriptions"], json!([]));
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/notifications/web-push/subscriptions/{viewer_sub}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(info["subscriptions"].as_array().unwrap().len(), 1);

    let (s, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(settings["notifications"]["web_push"]["min_severity"], "warning");
    assert_eq!(settings["meta"]["web_push_status"]["sent"], 0);
    let mut notifications = settings["notifications"].clone();
    notifications["web_push"] = json!({"enabled": false, "min_severity": "critical", "send_resolved": false});
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(notifications),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["web_push"]["min_severity"], "critical");
}

#[sqlx::test(migrations = "./migrations")]
async fn discovered_sensors_are_added_in_one_click(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app.call(Method::GET, "/api/discovery", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["auto_discovery"], true);
    assert!(body["scan_ends_at"].is_null());
    assert_eq!(body["devices"], json!([]));

    let filters = mqtt::desired_filters(&app.state);
    assert!(filters.contains("homeassistant/sensor/#"), "{filters:?}");
    assert!(filters.contains("shellies/+/sensor/+"));
    assert!(!filters.contains("#"));

    processor::process_message(
        &app.state,
        inbound(
            "homeassistant/sensor/0xa4c1/temperature/config",
            r#"{"state_topic":"zigbee2mqtt/bureau","device_class":"temperature","unit_of_measurement":"°C",
                "value_template":"{{ value_json.temperature }}","device":{"identifiers":["0xa4c1"],"name":"Bureau"}}"#,
            true,
        ),
    )
    .await;
    processor::process_message(
        &app.state,
        inbound("ShellyHTG3/garage/status/temperature:0", r#"{"id":0,"tC":12.5}"#, true),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let devices = body["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2, "{body}");
    let shelly = devices.iter().find(|d| d["source"] == "shelly").unwrap();
    let ha = devices.iter().find(|d| d["source"] == "home_assistant").unwrap();
    assert_eq!(shelly["configured"], false);
    assert_eq!(shelly["samples"][0]["value"], 12.5);
    let shelly_key = shelly["key"].as_str().unwrap().to_string();
    let ha_key = ha["key"].as_str().unwrap().to_string();

    let (s, room, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{room}");
    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{shelly_key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Capteur garage", "room_id": room["id"]})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    assert_eq!(device["kind"], "sensor");
    assert_eq!(device["room_id"], room["id"]);
    let (_, bindings, _) = app
        .call(
            Method::GET,
            &format!("/api/devices/{}/bindings", device["id"].as_str().unwrap()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(bindings[0]["topic"], "ShellyHTG3/garage");
    assert_eq!(bindings[0]["include_subtopics"], true);
    assert_eq!(bindings[0]["decoder"]["format"], "auto");
    assert!(mqtt::desired_filters(&app.state).contains("ShellyHTG3/garage/#"));

    // La mesure suivante est enregistrée par la nouvelle liaison.
    processor::process_message(
        &app.state,
        inbound("ShellyHTG3/garage/status/temperature:0", r#"{"id":0,"tC":12.7}"#, false),
    )
    .await;
    let (_, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    let garage = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["device_id"] == device["id"])
        .unwrap();
    let reading = garage["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "temperature")
        .unwrap();
    assert_eq!(reading["value"], 12.7, "{garage}");

    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{shelly_key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Doublon"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "déjà configuré");

    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/discovery/{ha_key}/ignored"),
            Some(&admin),
            Some(json!({"ignored": true})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let ha = body["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["key"] == ha_key.as_str())
        .unwrap();
    assert_eq!(ha["ignored"], true);
    let ignored: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery_ignored")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(ignored, 1, "mémorisé en base");

    let (s, _, _) = app
        .call(Method::POST, "/api/discovery/scan", Some(&admin), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "broker non connecté dans les tests");

    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    let mut mqtt_settings = settings["mqtt"].clone();
    mqtt_settings["ha_discovery_prefix"] = json!("ha/#");
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/mqtt",
            Some(&admin),
            Some(mqtt_settings.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    mqtt_settings["ha_discovery_prefix"] = json!("homeassistant");
    mqtt_settings["auto_discovery"] = json!(false);
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(mqtt_settings))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(!mqtt::desired_filters(&app.state).contains("homeassistant/sensor/#"));
}

#[sqlx::test(migrations = "./migrations")]
async fn discovered_shelly_shutters_are_added_with_their_commands(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    processor::process_message(
        &app.state,
        inbound(
            "shellyshutter/cuisine/status/cover:0",
            r#"{"id":0,"source":"init","state":"stopped","apower":0.0,"pos_control":true,"current_pos":30}"#,
            false,
        ),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let devices = body["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "{body}");
    let found = &devices[0];
    assert_eq!(found["source"], "shelly");
    assert_eq!(found["configured"], false);
    assert_eq!(found["shutter"]["position"], 30.0);
    let key = found["key"].as_str().unwrap().to_string();

    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Volet cuisine"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    assert_eq!(device["kind"], "shutter");
    assert_eq!(device["capabilities"]["position"], true);
    assert_eq!(
        device["config"]["command_topic"],
        "shellyshutter/cuisine/command/cover:0"
    );
    assert!(mqtt::desired_filters(&app.state).contains("shellyshutter/cuisine/status/cover:0"));

    // Le retour d'état du module est interprété, puis les commandes partent au bon format.
    processor::process_message(
        &app.state,
        inbound(
            "shellyshutter/cuisine/status/cover:0",
            r#"{"id":0,"state":"closed","pos_control":true,"current_pos":0}"#,
            false,
        ),
    )
    .await;
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "closed", "{list}");
    assert_eq!(list[0]["state"]["position"], 0.0);
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let uri = format!("/api/devices/{}/commands", device["id"].as_str().unwrap());
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &uri,
            Some(&admin),
            Some(json!({"command": "set_position", "value": 75})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[(
            "shellyshutter/cuisine/command/cover:0".to_string(),
            "pos,75".to_string()
        )]
    );

    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert_eq!(body["devices"][0]["configured"], true);
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Doublon"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "déjà configuré");
}

/// Candidats d'alarme de fumée d'après l'état courant des capteurs.
async fn smoke_alarms(app: &TestApp) -> Vec<alerts::Candidate> {
    let now = Utc::now();
    let snapshot = alerts::Snapshot {
        now,
        sensors: app.state.sensors.views(now),
        cameras: vec![],
        mqtt: app.state.mqtt.status(),
        storage: app.state.persister.stats(),
        gateway: app.state.cameras.gateway(),
        new_mqtt_drops: 0,
        active_keys: Default::default(),
        windows: Default::default(),
    };
    let rules = alerts::list_rules(&app.state.db).await.unwrap();
    alerts::evaluate(&rules, &snapshot)
        .into_iter()
        .filter(|c| c.kind == "smoke_alarm")
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn window_open_rule_is_installed_and_validated(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Règle installée par la migration, active d'office, avec rappel.
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    let rule = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "window_open")
        .expect("règle de fenêtre ouverte par défaut");
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["threshold"], 1.0);
    assert_eq!(rule["renotify_after_seconds"], 600);

    let input = |threshold: f64| json!({"name": "Chambre aérée", "kind": "window_open", "threshold": threshold, "renotify_after_seconds": 900});
    let (s, body, _) = app
        .call(Method::POST, "/api/alert-rules", Some(&admin), Some(input(0.6)))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (s, body, _) = app
        .call(Method::POST, "/api/alert-rules", Some(&admin), Some(input(10.0)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "threshold");

    // Utilisable comme déclencheur de scénario.
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(json!({"name": "Fenêtre", "definition": {
                "trigger": {"type": "alert", "kind": "window_open"},
                "actions": [{"type": "log_event", "message": "Fenêtre ouverte"}]
            }})),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
}

#[sqlx::test(migrations = "./migrations")]
async fn shelly_smoke_detectors_are_added_and_raise_alarms(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Règle installée par la migration, active d'office.
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    let rule = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "smoke_alarm")
        .expect("règle d'alarme de fumée par défaut");
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["severity"], "critical");
    assert_eq!(rule["delay_seconds"], 0);

    // Réveil périodique du détecteur : statut complet.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/events/rpc",
            r#"{"src":"shellyplussmoke-441793cc9d30","method":"NotifyFullStatus","params":{
                "smoke:0":{"id":0,"alarm":false,"mute":false},
                "devicepower:0":{"id":0,"battery":{"V":2.98,"percent":93},"external":{"present":false}},
                "sys":{"wakeup_period":86400}}}"#,
            false,
        ),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let found = &body["devices"][0];
    assert_eq!(found["bindings"][0]["kinds"], json!(["battery", "smoke"]), "{body}");
    let key = found["key"].as_str().unwrap().to_string();
    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Détecteur cuisine"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    let device_id = device["id"].as_str().unwrap().to_string();
    let (_, bindings, _) = app
        .call(
            Method::GET,
            &format!("/api/devices/{device_id}/bindings"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(bindings[0]["topic"], "detecteurs/cuisine");
    assert_eq!(bindings[0]["stale_after_seconds"], 95_040, "un réveil par jour");
    assert_eq!(bindings[0]["offline_after_seconds"], 181_440);
    assert!(smoke_alarms(&app).await.is_empty());

    // Alarme : notification immédiate du module, alertes réévaluées sans attendre.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/events/rpc",
            r#"{"method":"NotifyStatus","params":{"smoke:0":{"id":0,"alarm":true}}}"#,
            false,
        ),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(1), app.state.alert_check.notified())
        .await
        .expect("évaluation immédiate des alertes demandée");
    let (_, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    let detector = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["device_id"] == device_id.as_str())
        .unwrap();
    let smoke = detector["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "smoke")
        .unwrap();
    assert_eq!(smoke["value"], 1.0, "{detector}");
    assert_eq!(smoke["label"], "Fumée");
    let alarms = smoke_alarms(&app).await;
    assert_eq!(alarms.len(), 1);
    assert_eq!(alarms[0].message, "Fumée détectée — « Détecteur cuisine »");
    assert_eq!(alarms[0].severity, "critical");

    // Fin de l'alarme, rapportée par le statut générique.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/status/smoke:0",
            r#"{"id":0,"alarm":false,"mute":false}"#,
            false,
        ),
    )
    .await;
    assert!(smoke_alarms(&app).await.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn house_mode_is_persisted_and_drives_scenarios(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let mut signals = app.receivers.take().unwrap().automation;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, house, _) = app.call(Method::GET, "/api/house", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(house["mode"], "home");
    let (s, _, _) = app
        .call(Method::PUT, "/api/house", Some(&viewer), Some(json!({"mode": "away"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "changement réservé aux administrateurs");
    let (s, _, _) = app
        .call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "garage"})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "mode inconnu");

    let (s, house, _) = app
        .call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;
    assert_eq!(s, StatusCode::OK, "{house}");
    assert_eq!(house["mode"], "away");
    assert_eq!(house["changed_by"], "user:admin");
    match signals.try_recv() {
        Ok(smart_home::automation::Signal::HouseMode { mode, previous }) => {
            assert_eq!(mode, smart_home::house::HouseMode::Away);
            assert_eq!(previous, smart_home::house::HouseMode::Home);
        }
        other => panic!("signal attendu : {other:?}"),
    }
    // Même mode : rien ne change, aucun déclenchement.
    app.call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;
    assert!(signals.try_recv().is_err());
    let (_, overview, _) = app.call(Method::GET, "/api/overview", Some(&viewer), None).await;
    assert_eq!(overview["house"]["mode"], "away");

    // Action de scénario : pas de déclenchement en cascade.
    let definition = json!({
        "trigger": {"type": "house_mode", "mode": "away"},
        "conditions": [{"type": "house_mode", "modes": ["away"]}],
        "actions": [{"type": "set_house_mode", "mode": "vacation"}]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Vacances", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Vacances", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Vacation);
    assert!(
        signals.try_recv().is_err(),
        "un scénario ne déclenche pas d'autre scénario"
    );

    let reloaded = smart_home::house::HouseService::load(&pool).await.unwrap();
    assert_eq!(
        reloaded.mode(),
        smart_home::house::HouseMode::Vacation,
        "mode conservé au redémarrage"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_can_be_hidden_configured_and_armed(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let _writer = app.spawn_persister();
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    // Masqué par défaut : visible des lecteurs comme tel, sans journal ni armement.
    let (s, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{state}");
    assert_eq!(state["enabled"], false);
    assert_eq!(state["journal"], json!([]));
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&viewer), None).await;
    assert_eq!(settings["babyphone"]["enabled"], false);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": true})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "module masqué");
    let (s, _, _) = app
        .call(Method::PUT, "/api/babyphone/armed", None, Some(json!({"armed": true})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Réglages : administrateurs uniquement, références et bornes vérifiées.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&viewer),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true, "camera_id": Uuid::new_v4()})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "camera_id");
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Chambre", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let mut babyphone = json!({
        "enabled": true,
        "name": "Chambre des jumeaux",
        "camera_id": cam["id"],
        "monitoring": "manual",
        "sound_threshold_db": 3,
    });
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(babyphone.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "sound_threshold_db");
    babyphone["sound_threshold_db"] = json!(-45);
    let (s, saved, _) = app
        .call(Method::PUT, "/api/settings/babyphone", Some(&admin), Some(babyphone))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["sound_trigger_seconds"], 3, "valeurs par défaut complétées");

    // Armement manuel par un lecteur connecté, conservé au redémarrage et journalisé.
    let (_, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(state["enabled"], true);
    assert_eq!(state["monitoring_active"], false, "désarmé");
    let (s, state, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{state}");
    assert_eq!(state["arm"]["armed"], true);
    assert_eq!(state["arm"]["changed_by"], "user:lecteur");
    assert_eq!(state["monitoring_active"], true);
    let reloaded = smart_home::babyphone::BabyphoneService::load(&pool).await.unwrap();
    assert!(reloaded.arm_state().armed, "armement conservé au redémarrage");
    let mut journal = Value::Null;
    for _ in 0..50 {
        journal = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await.1["journal"].clone();
        if journal.as_array().is_some_and(|j| !j.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        journal[0]["message"], "Chambre des jumeaux : surveillance armée",
        "{journal}"
    );

    // Masqué de nouveau : plus de surveillance ni d'armement, l'état est conservé.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (_, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(state["enabled"], false);
    assert_eq!(state["monitoring_active"], false);
    assert_eq!(state["arm"]["armed"], true);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": false})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_manual_recording_is_open_to_signed_in_accounts(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let record = |cookie: Option<&str>, method: Method| {
        let body = (method == Method::POST).then(|| json!({"seconds": 300}));
        let cookie = cookie.map(str::to_string);
        let app = &app;
        async move { app.call(method, "/api/babyphone/record", cookie.as_deref(), body).await }
    };

    let (s, _, _) = record(None, Method::POST).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT, "module masqué : {body}");

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"].as_str().unwrap().contains("aucune caméra"),
        "{body}"
    );

    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Chambre", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true, "camera_id": cam["id"]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"].as_str().unwrap().contains("désactivé"),
        "enregistrement désactivé par défaut : {body}"
    );

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/cameras",
            Some(&admin),
            Some(
                json!({"layout": "auto", "max_simultaneous_streams": 4, "recording_enabled": true,
                        "recording_retention_days": 7, "recording_default_seconds": 60}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    // Un lecteur atteint la caméra de la chambre (refusé depuis la page Caméras).
    let (s, _, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{}/record", cam["id"].as_str().unwrap()),
            Some(&viewer),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = record(Some(&viewer), Method::DELETE).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("aucun enregistrement en cours"),
        "{body}"
    );
    let (s, _, _) = record(None, Method::DELETE).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

/// Caméra Shelly simulée pendant `call` : répond à chaque requête RPC publiée
/// (`Camera.GetConfig`, `Camera.SetConfig` qui fusionne la configuration
/// reçue) jusqu'à la fin de l'appel, puis renvoie son résultat et les requêtes
/// traitées. Aucun délai propre : sur une CI lente, l'appel peut mettre
/// plusieurs secondes à publier, et seul le délai RPC du serveur borne
/// l'attente d'une réponse.
async fn with_fake_shelly_camera<T>(
    app: &TestApp,
    config: &mut Value,
    call: impl Future<Output = T>,
) -> (T, Vec<(String, Value)>) {
    // Relevé avant le premier poll de l'appel : aucune requête ne peut précéder.
    let start = app.publisher.published.lock().unwrap().len();
    let mut handled = Vec::new();
    let mut call = std::pin::pin!(call);
    loop {
        loop {
            let next = app
                .publisher
                .published
                .lock()
                .unwrap()
                .get(start + handled.len())
                .cloned();
            let Some((topic, payload)) = next else {
                break;
            };
            let request: Value = serde_json::from_str(&payload).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Camera.GetConfig" => config.clone(),
                "Camera.SetConfig" => {
                    for (key, value) in request["params"]["config"].as_object().unwrap() {
                        config[key] = value.clone();
                    }
                    json!({"restart_required": false})
                }
                other => panic!("méthode inattendue : {other}"),
            };
            let reply =
                json!({"id": request["id"], "src": "shellycamera-a0b1c2", "dst": request["src"], "result": result});
            processor::process_message(
                &app.state,
                inbound(
                    &format!("{}/rpc", request["src"].as_str().unwrap()),
                    &reply.to_string(),
                    false,
                ),
            )
            .await;
            handled.push((topic, request));
        }
        tokio::select! {
            output = &mut call => return (output, handled),
            () = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_shelly_camera_is_tuned_over_mqtt_rpc(pool: PgPool) {
    let mut app = setup(pool).await;
    let _writer = app.spawn_persister();
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    assert!(mqtt::desired_filters(&app.state).contains("smart-home-dashboard-rpc/rpc"));
    let uri = "/api/babyphone/camera-settings";

    // Sans préfixe : rien n'est envoyé ; réglages réservés aux administrateurs.
    let (s, body, _) = app.call(Method::GET, uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, _, _) = app.call(Method::GET, uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"camera_mqtt_prefix": "cameras/#"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "camera_mqtt_prefix");
    let (s, saved, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"camera_mqtt_prefix": "cameras/chambre"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    // Lecture : `Camera.GetConfig` sur `<préfixe>/rpc`, réponse sur le topic RPC du tableau de bord.
    let mut camera = json!({
        "id": 0,
        "motion": {"sensitivity": "medium", "recording": {"enable": true}},
        "night_vision": {"mode": "auto", "ir_leds": true, "light_threshold": 50, "sensitivity": 50}
    });
    let ((s, body, _), requests) =
        with_fake_shelly_camera(&app, &mut camera, app.call(Method::GET, uri, Some(&admin), None)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].0, "cameras/chambre/rpc");
    assert_eq!(requests[0].1["method"], "Camera.GetConfig");
    assert_eq!(requests[0].1["params"], json!({"id": 0}));
    assert_eq!(
        body["settings"],
        json!({"night_vision_mode": "auto", "ir_leds": true, "light_threshold": 50, "day_night_sensitivity": 50, "motion_sensitivity": "medium"})
    );
    assert_eq!(body["unsupported"], json!([]));
    assert_eq!(app.state.rpc.pending(), 0);

    // Écriture : soumise à l'autorisation des commandes, bornes vérifiées avant tout envoi.
    let changes = json!({"ir_leds": false, "light_threshold": 50, "motion_sensitivity": "high"});
    let (s, _, _) = app.call(Method::PUT, uri, Some(&admin), Some(changes.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"device_commands_enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let sent = app.publisher.published.lock().unwrap().len();
    let (s, body, _) = app
        .call(Method::PUT, uri, Some(&admin), Some(json!({"light_threshold": 150})))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(app.publisher.published.lock().unwrap().len(), sent);

    // Lecture, écriture des objets complets (autres champs conservés), relecture.
    let ((s, body, _), requests) = with_fake_shelly_camera(
        &app,
        &mut camera,
        app.call(Method::PUT, uri, Some(&admin), Some(changes)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let methods: Vec<&str> = requests.iter().map(|(_, r)| r["method"].as_str().unwrap()).collect();
    assert_eq!(methods, ["Camera.GetConfig", "Camera.SetConfig", "Camera.GetConfig"]);
    assert_eq!(
        requests[1].1["params"],
        json!({"id": 0, "config": {
            "night_vision": {"mode": "auto", "ir_leds": false, "light_threshold": 50, "sensitivity": 50},
            "motion": {"sensitivity": "high", "recording": {"enable": true}}
        }})
    );
    assert_eq!(body["settings"]["ir_leds"], false);
    assert_eq!(body["settings"]["motion_sensitivity"], "high");
    assert_eq!(body["restart_required"], false);

    let is_tuning = |e: &Value| {
        e["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("Réglages de la caméra Shelly"))
    };
    let mut events = Value::Null;
    for _ in 0..50 {
        events = app
            .call(Method::GET, "/api/events?category=config", Some(&admin), None)
            .await
            .1;
        if events["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(is_tuning))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let event = events["items"]
        .as_array()
        .and_then(|items| items.iter().find(|e| is_tuning(e)))
        .unwrap_or_else(|| panic!("{events}"));
    assert_eq!(event["source"], "user:admin");
    assert_eq!(
        event["message"],
        "Réglages de la caméra Shelly « cameras/chambre » modifiés : LED infrarouges éteintes, sensibilité du mouvement élevée"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn branches_follow_conditions_at_execution_time(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Absents : vacances ; sinon journal puis mode absent ; dans tous les cas, suite commune.
    let definition = json!({
        "trigger": {"type": "interval", "minutes": 10},
        "actions": [
            {"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}],
             "then": [{"type": "set_house_mode", "mode": "vacation"}],
             "else": [{"type": "log_event", "message": "présents"}, {"type": "set_house_mode", "mode": "away"}]},
            {"type": "log_event", "message": "suite"}
        ]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Branches", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["definition"]["actions"][0]["else"][0]["message"], "présents");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();

    smart_home::automation::execute(&app.state, rule_id, "Branches", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Away);
    // Conditions réévaluées à chaque exécution : la branche « oui » est suivie.
    smart_home::automation::execute(&app.state, rule_id, "Branches", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Vacation);

    let runs: Vec<(String, Value)> =
        sqlx::query_as("SELECT status, result FROM automation_runs WHERE rule_id = $1 ORDER BY id")
            .bind(rule_id)
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(runs.len(), 2);
    let (status, first) = &runs[0];
    assert_eq!(status, "success");
    assert_eq!(first["actions"][0]["branch"], "else", "{first}");
    assert_eq!(first["actions"][0]["conditions"][0]["ok"], false);
    assert_eq!(first["actions"][0]["actions"][1]["action"], "set_house_mode");
    assert_eq!(first["actions"][1]["action"], "log_event");
    assert_eq!(runs[1].1["actions"][0]["branch"], "then", "{}", runs[1].1);
}

#[sqlx::test(migrations = "./migrations")]
async fn switches_are_commanded_and_confirmed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise", "kind": "switch", "config": {"command_topic": "prise/#"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, plug, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Prise lave-linge", "kind": "switch",
                "config": {
                    "command_topic": "cmnd/lavelinge/POWER", "payload_on": "ON", "payload_off": "OFF",
                    "state_topic": "stat/lavelinge/POWER", "state_format": "text",
                    "state_on": ["ON"], "state_off": ["OFF"], "min_command_interval_ms": 100
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plug}");
    let id = plug["id"].as_str().unwrap();
    let uri = format!("/api/devices/{id}/commands");
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    let (_, list, _) = app.call(Method::GET, "/api/switches", Some(&admin), None).await;
    assert_eq!(list[0]["configured"], true);
    assert!(list[0]["state"].is_null());
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "toggle"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "bascule impossible sans état connu : {body}");
    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "commande de volet refusée");

    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "on"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "sent");
    processor::process_message(&app.state, inbound("stat/lavelinge/POWER", "ON", false)).await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed");
    assert_eq!(history[0]["command"], "on");
    let (_, list, _) = app.call(Method::GET, "/api/switches", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["on"], true);

    tokio::time::sleep(Duration::from_millis(150)).await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "toggle"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["command"], "off", "bascule résolue d'après l'état rapporté");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("cmnd/lavelinge/POWER".to_string(), "ON".to_string()),
            ("cmnd/lavelinge/POWER".to_string(), "OFF".to_string())
        ]
    );

    // Scénario : commande de prise validée selon le type d'équipement.
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Couper", "definition": {
                "trigger": {"type": "schedule", "at": "23:00"},
                "actions": [{"type": "device_command", "device_id": id, "command": "off"}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Invalide", "definition": {
                "trigger": {"type": "schedule", "at": "23:00"},
                "actions": [{"type": "device_command", "device_id": id, "command": "close"}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn garage_doors_and_gates_never_move_the_wrong_way(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    // Porte de garage : relais en impulsion, contact de fin de course « fermé ».
    let (s, garage, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Porte du garage", "kind": "garage_door",
                "config": {
                    "command_topic": "garage/rpc", "payloads": {"pulse": "PULSE"},
                    "state_topic": "garage/status/input:0", "state_path": "state",
                    "state_values": {"closed": ["true"], "open": ["false"]},
                    "min_command_interval_ms": 500
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{garage}");
    let id = garage["id"].as_str().unwrap().to_string();
    let uri = format!("/api/devices/{id}/commands");
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[0]["kind"], "garage_door");
    assert_eq!(list[0]["control"], "pulse");
    assert_eq!(list[0]["configured"], true);
    assert!(list[0]["state"].is_null());

    // État inconnu : sens incertain, seule l'impulsion est envoyée.
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    processor::process_message(
        &app.state,
        inbound("garage/status/input:0", r#"{"id":0,"state":false}"#, false),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["command"], "pulse");
    assert_eq!(history[0]["status"], "confirmed");
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "open");

    // Ouverte : « ouvrir » refusé, « fermer » envoie l'impulsion.
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "close"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    processor::process_message(
        &app.state,
        inbound("garage/status/input:0", r#"{"id":0,"state":true}"#, false),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["command"], "close");
    assert_eq!(history[0]["status"], "confirmed");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("garage/rpc".to_string(), "PULSE".to_string()),
            ("garage/rpc".to_string(), "PULSE".to_string())
        ]
    );

    // Impulsion non confirmée : le sens est incertain, « ouvrir » est refusé ;
    // une nouvelle impulsion (pour arrêter) reste possible.
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(app.publisher.published.lock().unwrap().len(), 4);

    // Journal : la fermeture est consignée (l'ouverture partait d'un état inconnu).
    let db = app.state.db.clone();
    let mut logged = 0;
    for _ in 0..50 {
        logged = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM events WHERE device_id = $1 AND message = '« Porte du garage » fermée'",
        )
        .bind(Uuid::parse_str(&id).unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
        if logged > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(logged, 1);

    // Portail : commandes séparées, ouverture piéton sur un autre module.
    let (s, gate, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Portail", "kind": "gate",
                "config": {
                    "control": "separate", "command_topic": "portail/command/cover:0",
                    "payloads": {"open": "open", "close": "close", "pedestrian": "on"},
                    "pedestrian_topic": "pieton/command/switch:0"
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{gate}");
    let gate_uri = format!("/api/devices/{}/commands", gate["id"].as_str().unwrap());
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &gate_uri,
            Some(&admin),
            Some(json!({"command": "pedestrian"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "unconfirmable");
    assert_eq!(
        app.publisher.published.lock().unwrap().last().unwrap(),
        &("pieton/command/switch:0".to_string(), "on".to_string())
    );
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[1]["kind"], "gate");
    assert_eq!(list[1]["pedestrian"], true);
    assert_eq!(list[1]["can_stop"], false);
    assert_eq!(list[1]["has_feedback"], false);

    // Scénarios : « fermer » oui, l'impulsion non.
    let definition = |command: &str| {
        json!({
            "trigger": {"type": "schedule", "at": "22:00"},
            "actions": [{"type": "device_command", "device_id": id, "command": command}]
        })
    };
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Actionner le garage", "definition": definition("pulse")})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Fermer le garage", "definition": definition("close")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");

    // Déjà fermée : le scénario réussit sans rien envoyer.
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let sent = app.publisher.published.lock().unwrap().len();
    let def: smart_home::automation::Definition = serde_json::from_value(definition("close")).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Fermer le garage", &def, json!({"type": "test"})).await;
    let status: String = sqlx::query_scalar("SELECT status FROM automation_runs WHERE rule_id = $1")
        .bind(rule_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "success");
    assert_eq!(app.publisher.published.lock().unwrap().len(), sent);

    // Jamais exposés à la commande vocale.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&admin),
            Some(json!({"devices": [id]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn comfort_insights_summarize_the_night_and_the_week(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await;
    processor::process_message(
        &app.state,
        inbound("maison/chambre", r#"{"temperature":20.5,"humidity":72}"#, false),
    )
    .await;
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(
                json!({"temperature_min": 19, "temperature_max": 24, "humidity_min": 35, "humidity_max": 60,
                        "night_start": "20:00", "night_end": "20:00"}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "nuit vide : {body}");

    let (_, insights, _) = app
        .call(Method::GET, "/api/comfort/insights", Some(&viewer), None)
        .await;
    let from: chrono::DateTime<Utc> = insights["night"]["from"].as_str().unwrap().parse().unwrap();
    let to: chrono::DateTime<Utc> = insights["night"]["to"].as_str().unwrap().parse().unwrap();
    assert_eq!((to - from).num_hours(), 11, "20:00 → 07:00 par défaut");
    // Nuit : 18 °C la première moitié, 20 °C ensuite ; semaine humide (75 %).
    let half = from + (to - from) / 2;
    let mut rows: Vec<(chrono::DateTime<Utc>, &str, f64)> = Vec::new();
    let mut t = from;
    while t < to {
        rows.push((t, "temperature", if t < half { 18.0 } else { 20.0 }));
        t += chrono::Duration::minutes(30);
    }
    let mut t = Utc::now() - chrono::Duration::days(6);
    while t < Utc::now() {
        rows.push((t, "humidity", 75.0));
        t += chrono::Duration::hours(2);
    }
    for (ts, kind, value) in rows {
        sqlx::query("INSERT INTO measurements (device_id, kind, ts, value, unit) VALUES ($1, $2, $3, $4, '') ON CONFLICT DO NOTHING")
            .bind(device)
            .bind(kind)
            .bind(ts)
            .bind(value)
            .execute(&app.state.db)
            .await
            .unwrap();
    }
    let (s, insights, _) = app
        .call(Method::GET, "/api/comfort/insights", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{insights}");
    let room = &insights["rooms"][0];
    assert_eq!(room["device_id"], device.to_string());
    let night = &room["night"]["temperature"];
    assert_eq!(night["min"], 18.0);
    assert_eq!(night["max"], 20.0);
    let below = night["below_seconds"].as_i64().unwrap();
    assert!((below - (half - from).num_seconds()).abs() <= 1, "{night}");
    assert_eq!(room["mold"]["level"], "high", "{room}");
    assert!(room["mold"]["observed_hours_7d"].as_f64().unwrap() > 100.0);
    assert!(
        room["mold"]["cold_spot_humidity"].is_null(),
        "pas de température extérieure"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_timeline_lists_detections_and_recordings(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    app.call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;

    let start = Utc::now() - chrono::Duration::minutes(5);
    use smart_home::cameras::{onvif::Detection, timeline};
    // Sans ONVIF, pas de photo : la détection est tout de même enregistrée.
    timeline::record_start(app.state.clone(), camera_id, Detection::Person, start).await;
    timeline::record_end(
        app.state.db.clone(),
        camera_id,
        Some(Detection::Person),
        start + chrono::Duration::seconds(40),
    )
    .await;
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
         VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
    )
    .bind(Uuid::new_v4())
    .bind(camera_id)
    .bind(start)
    .bind(start + chrono::Duration::seconds(60))
    .execute(&app.state.db)
    .await
    .unwrap();

    let (s, _, _) = app.call(Method::GET, "/api/cameras/timeline", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, day, _) = app
        .call(Method::GET, "/api/cameras/timeline", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{day}");
    let detection = &day["detections"][0];
    assert_eq!(detection["detection"], "person");
    assert_eq!(detection["house_mode"], "away");
    assert_eq!(detection["has_snapshot"], false);
    assert!(detection["ended_at"].is_string());
    assert_eq!(day["recordings"][0]["status"], "completed");
    let (_, other, _) = app
        .call(
            Method::GET,
            &format!("/api/cameras/timeline?date=2020-01-01&camera_id={camera_id}"),
            Some(&viewer),
            None,
        )
        .await;
    assert!(other["detections"].as_array().unwrap().is_empty());

    let id = detection["id"].as_i64().unwrap();
    let uri = format!("/api/cameras/detections/{id}/snapshot");
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "pas de photo");
    sqlx::query("UPDATE camera_detections SET snapshot = $2 WHERE id = $1")
        .bind(id)
        .bind(vec![0xFF_u8, 0xD8, 0xFF])
        .execute(&app.state.db)
        .await
        .unwrap();
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn timeline_detections_can_be_favorited_and_deleted(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    use smart_home::cameras::{onvif::Detection, timeline};
    let old = Utc::now() - chrono::Duration::days(30);
    timeline::record_start(app.state.clone(), camera_id, Detection::Person, old).await;
    timeline::record_start(
        app.state.clone(),
        camera_id,
        Detection::Motion,
        old + chrono::Duration::hours(2),
    )
    .await;
    // Vidéo démarrée 10 s après la première détection, et une autre sans rapport.
    for start in [old + chrono::Duration::seconds(10), old + chrono::Duration::hours(5)] {
        sqlx::query(
            "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
             VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
        )
        .bind(Uuid::new_v4())
        .bind(camera_id)
        .bind(start)
        .bind(start + chrono::Duration::seconds(60))
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections ORDER BY started_at")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let (person, motion) = (ids[0], ids[1]);

    // Favoris : tout utilisateur connecté, pas l'invité du mode kiosque.
    let favorite = format!("/api/cameras/detections/{person}/favorite");
    let (s, _, _) = app
        .call(Method::PUT, &favorite, None, Some(json!({"favorite": true})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/cameras/detections/999999/favorite",
            Some(&viewer),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, row, _) = app
        .call(Method::PUT, &favorite, Some(&viewer), Some(json!({"favorite": true})))
        .await;
    assert_eq!(s, StatusCode::OK, "{row}");
    assert_eq!(row["favorite"], true);
    assert_eq!(row["detection"], "person");

    let (s, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{favorites}");
    let detections = favorites["detections"].as_array().unwrap();
    assert_eq!(detections.len(), 1);
    assert_eq!(detections[0]["id"], person);
    assert_eq!(
        favorites["recordings"].as_array().unwrap().len(),
        1,
        "seule la vidéo qui couvre le favori : {favorites}"
    );
    let (_, other, _) = app
        .call(
            Method::GET,
            &format!("/api/cameras/favorites?camera_id={}", Uuid::new_v4()),
            Some(&viewer),
            None,
        )
        .await;
    assert!(other["detections"].as_array().unwrap().is_empty());

    // La purge de la durée de conservation épargne les favoris.
    assert_eq!(timeline::purge(&app.state.db, 7).await.unwrap(), 1);
    let left: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(left, vec![person]);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/cameras/detections/{motion}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "déjà purgée");

    // Suppression : administrateurs ; la vidéo qui ne couvre plus aucune
    // détection est effacée avec elle, pas l'autre.
    let one = format!("/api/cameras/detections/{person}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert!(favorites["detections"].as_array().unwrap().is_empty());
    let recordings: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(recordings, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn favorite_videos_are_copied_and_selections_handled(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    use smart_home::cameras::{onvif::Detection, recording, saved, timeline};
    let old = Utc::now() - chrono::Duration::days(30);
    // Deux détections couvertes par la même vidéo, une troisième par une autre.
    for at in [
        old,
        old + chrono::Duration::seconds(20),
        old + chrono::Duration::hours(1),
    ] {
        timeline::record_start(app.state.clone(), camera_id, Detection::Person, at).await;
    }
    let (shared, single) = (Uuid::new_v4(), Uuid::new_v4());
    for (id, start) in [
        (shared, old + chrono::Duration::seconds(10)),
        (single, old + chrono::Duration::hours(1)),
    ] {
        sqlx::query(
            "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
             VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
        )
        .bind(id)
        .bind(camera_id)
        .bind(start)
        .bind(start + chrono::Duration::seconds(60))
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections ORDER BY started_at")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let (first, second, third) = (ids[0], ids[1], ids[2]);
    let dir = app.state.config.saved_videos_dir.clone();
    let copy = dir.join(format!("{shared}.mp4"));
    let saved_bytes = |id: Uuid| {
        let db = app.state.db.clone();
        async move {
            sqlx::query_scalar::<_, Option<i64>>("SELECT saved_bytes FROM recordings WHERE id = $1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };

    // Copie simulée (pas de passerelle dans les tests), préparée avant toute
    // synchronisation : celles lancées en tâche de fond la trouvent cohérente.
    let fake_copy = || {
        let db = app.state.db.clone();
        let (dir, copy) = (dir.clone(), copy.clone());
        async move {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&copy, b"\"copie\"").unwrap();
            sqlx::query("UPDATE recordings SET saved_bytes = 7 WHERE id = $1")
                .bind(shared)
                .execute(&db)
                .await
                .unwrap();
        }
    };
    fake_copy().await;

    // Favoris groupés : sélection validée, détections inconnues ignorées.
    let favorite = |ids: Value, favorite: bool| json!({"ids": ids, "favorite": favorite});
    let uri = "/api/cameras/detections/favorite";
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!([]), true)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let too_many: Vec<i64> = (1..=501).collect();
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!(too_many), true)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, rows, _) = app
        .call(
            Method::PUT,
            uri,
            Some(&viewer),
            Some(favorite(json!([first, 999_999, first]), true)),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{rows}");
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["favorite"], true);
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, Some(7), "copie d'un favori gardée");

    // Copie servie à la place de la passerelle, jamais purgée.
    let (s, video, _) = app
        .call(
            Method::GET,
            &format!("/api/recordings/{shared}/video"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(video, "copie");
    let (_, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert_eq!(favorites["recordings"][0]["saved_bytes"], 7);
    assert_eq!(
        recording::purge(&app.state.db, 7).await.unwrap(),
        1,
        "seule la vidéo non copiée"
    );
    assert_eq!(saved_bytes(shared).await, Some(7));

    // Fichiers inconnus du dossier : seules les copies orphelines sont effacées.
    let orphan = dir.join(format!("{}.mp4", Uuid::new_v4()));
    std::fs::write(&orphan, b"x").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    saved::sync(&app.state).await;
    assert!(copy.exists() && !orphan.exists() && dir.join("notes.txt").exists());

    // Copie absente (base restaurée sans le volume) : à refaire.
    std::fs::remove_file(&copy).unwrap();
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, None);

    // Plus de favori : copie effacée.
    fake_copy().await;
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!([first]), false)))
        .await;
    assert_eq!(s, StatusCode::OK);
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, None);
    assert!(!copy.exists());

    // Suppression groupée : administrateurs ; la vidéo partagée reste tant
    // qu'elle couvre une détection.
    let delete = |ids: Value| json!({ "ids": ids });
    let bulk = "/api/cameras/detections/delete";
    let (s, _, _) = app
        .call(Method::POST, bulk, Some(&viewer), Some(delete(json!([first]))))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(Method::POST, bulk, Some(&admin), Some(delete(json!([first]))))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"deleted": 1, "videos": 0}));
    let (_, body, _) = app
        .call(
            Method::POST,
            bulk,
            Some(&admin),
            Some(delete(json!([second, third, 999_999]))),
        )
        .await;
    assert_eq!(
        body,
        json!({"deleted": 2, "videos": 1}),
        "vidéo partagée effacée, l'autre déjà purgée"
    );
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[sqlx::test(migrations = "./migrations")]
async fn floor_plans_store_an_image_and_item_positions(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, plans, _) = app.call(Method::GET, "/api/floor-plans", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(plans.as_array().unwrap().is_empty());
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/floor-plans",
            Some(&viewer),
            Some(json!({"name": "Étage"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, plan, _) = app
        .call(
            Method::POST,
            "/api/floor-plans",
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plan}");
    let id = plan["id"].as_str().unwrap();
    assert!(plan["image_type"].is_null());

    let sensor = app
        .create_sensor(&admin, "maison/salon", json!({"format": "auto"}))
        .await;
    let uri = format!("/api/floor-plans/{id}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": Uuid::new_v4(), "x": 0.5, "y": 0.5}]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, plan, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": sensor, "x": 0.3, "y": 0.4}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{plan}");
    assert_eq!(plan["items"][0]["x"], 0.3);

    let upload = |bytes: Vec<u8>, cookie: &str, origin: Option<&str>| {
        let mut req = Request::builder()
            .method(Method::PUT)
            .uri(format!("{uri}/image"))
            .header(header::HOST, "dashboard.local")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/octet-stream");
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        app.router.clone().oneshot(req.body(Body::from(bytes)).unwrap())
    };
    // Image de 300 Ko : au-delà de la limite générale de 64 Ko.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(300 * 1024, 7);
    let resp = upload(png.clone(), &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = upload(png.clone(), &admin, Some("http://evil.example")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "origine contrôlée");
    let resp = upload(png.clone(), &viewer, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let resp = upload(b"<svg onload=alert(1)>".to_vec(), &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "SVG refusé");
    let resp = upload(vec![0xFF; 6 * 1024 * 1024], &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let resp = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{uri}/image"))
                .header(header::HOST, "dashboard.local")
                .header(header::COOKIE, &viewer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(resp.into_body().collect().await.unwrap().to_bytes().len(), png.len());

    // La limite générale reste appliquée aux autres routes.
    let big = json!({"name": "x".repeat(100 * 1024)});
    let (s, _, _) = app.call(Method::POST, "/api/rooms", Some(&admin), Some(big)).await;
    // Sans Content-Length, le dépassement est signalé à la lecture du JSON (400) ;
    // sans limite, ce nom trop long donnerait une erreur de validation (422).
    assert!(
        s == StatusCode::PAYLOAD_TOO_LARGE || s == StatusCode::BAD_REQUEST,
        "{s}"
    );

    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
}

fn totp_code(secret: &str, offset: i64) -> String {
    use smart_home::totp::{base32_decode, hotp, step_at};
    let step = step_at(Utc::now()) + offset;
    format!("{:06}", hotp(&base32_decode(secret).unwrap(), step as u64))
}

#[sqlx::test(migrations = "./migrations")]
async fn two_factor_authentication(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (_, status, _) = app.call(Method::GET, "/api/auth/totp", Some(&admin), None).await;
    assert_eq!(status["enabled"], false);

    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&admin),
            Some(json!({"password": "faux"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "mot de passe exigé");
    let (s, setup, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&admin),
            Some(json!({"password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{setup}");
    let secret = setup["secret"].as_str().unwrap().to_string();
    assert!(setup["otpauth_uri"].as_str().unwrap().contains(&secret));
    assert!(
        setup["qr_svg"].as_str().unwrap().starts_with("<?xml") || setup["qr_svg"].as_str().unwrap().contains("<svg")
    );
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/enable",
            Some(&admin),
            Some(json!({"code": "000000"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let first_code = totp_code(&secret, 0);
    let (s, enabled, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/enable",
            Some(&admin),
            Some(json!({"code": first_code})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{enabled}");
    let recovery: Vec<String> = serde_json::from_value(enabled["recovery_codes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    let (_, users, _) = app.call(Method::GET, "/api/users", Some(&admin), None).await;
    assert!(
        users
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "admin" && u["totp_enabled"] == true)
    );

    // Connexion en deux étapes : pas de session après le seul mot de passe.
    let login = || {
        app.call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
    };
    let (s, step1, cookie) = login().await;
    assert_eq!(s, StatusCode::OK);
    assert!(step1["user"].is_null() && cookie.is_none());
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let second = |challenge: String, code: String| {
        app.call(
            Method::POST,
            "/api/auth/login/totp",
            None,
            Some(json!({"challenge": challenge, "code": code})),
        )
    };
    let (s, _, _) = second(challenge.clone(), first_code).await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "code déjà utilisé à l'activation : pas de rejeu"
    );
    let (s, me, cookie) = second(challenge.clone(), totp_code(&secret, 1)).await;
    assert_eq!(s, StatusCode::OK, "{me}");
    assert_eq!(me["user"]["username"], "admin");
    let session = cookie.unwrap().split(';').next().unwrap().to_string();
    let (s, _, _) = app.call(Method::GET, "/api/auth/totp", Some(&session), None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = second(challenge, totp_code(&secret, 1)).await;
    assert_eq!(s, StatusCode::CONFLICT, "défi consommé");

    // Code de secours : valable une seule fois.
    let (_, step1, _) = login().await;
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let (s, _, cookie) = second(challenge, recovery[0].to_uppercase()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(cookie.is_some());
    let (_, step1, _) = login().await;
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let (s, _, _) = second(challenge, recovery[0].clone()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, status, _) = app.call(Method::GET, "/api/auth/totp", Some(&session), None).await;
    assert_eq!(status["recovery_codes_left"], 9);

    // Un administrateur réinitialise la double authentification d'un autre compte.
    let viewer = app.viewer().await;
    let (_, setup, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&viewer),
            Some(json!({"password": VIEWER_PASSWORD})),
        )
        .await;
    let viewer_secret = setup["secret"].as_str().unwrap().to_string();
    app.call(
        Method::POST,
        "/api/auth/totp/enable",
        Some(&viewer),
        Some(json!({"code": totp_code(&viewer_secret, 0)})),
    )
    .await;
    let (_, users, _) = app.call(Method::GET, "/api/users", Some(&session), None).await;
    let viewer_id = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "lecteur")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/users/{viewer_id}/reset-totp"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/users/{viewer_id}/reset-totp"),
            Some(&session),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.viewer().await; // connexion directe par mot de passe

    // Désactivation : mot de passe et code requis.
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&session),
            Some(json!({"password": ADMIN_PASSWORD, "code": "123456"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&session),
            Some(json!({"password": ADMIN_PASSWORD, "code": recovery[1]})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.admin().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn allergy_journal_belongs_to_each_account(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _, _) = app.call(Method::GET, "/api/allergies", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let viewer = app.viewer().await;
    let admin = app.admin().await;
    let today = Utc::now().with_timezone(&chrono_tz::Europe::Paris).date_naive();
    let day = |offset: i64| (today + chrono::Duration::days(offset)).to_string();

    // Pics de pollens : seuls les jours écoulés entrent dans l'historique.
    let levels = |birch: f64| PollenLevels {
        birch: Some(birch),
        grass: Some(4.0),
        ..PollenLevels::default()
    };
    let forecast = PollenData {
        attribution: "test".into(),
        current: levels(80.0),
        daily: [(-1, 40.0), (0, 120.0), (1, 300.0)]
            .map(|(offset, birch)| PollenDay {
                date: day(offset),
                levels: levels(birch),
            })
            .to_vec(),
    };
    pollen::store_history(&app.state.db, &forecast, today).await.unwrap();

    let entry = json!({"severity": 3, "symptoms": ["sneezing", "itchy_eyes"], "medication": true, "note": "  Balade en forêt  "});
    let (s, saved, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            Some(entry),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["day"], day(0));
    assert_eq!(saved["note"], "Balade en forêt");
    assert_eq!(saved["symptoms"], json!(["sneezing", "itchy_eyes"]));

    let (s, body, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(1)),
            Some(&viewer),
            Some(json!({"severity": 9, "symptoms": ["inconnu"]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["day", "severity", "symptoms.0"]);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/allergies/pas-une-date",
            Some(&viewer),
            Some(json!({"severity": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Nouvelle saisie du même jour : remplacement.
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            Some(json!({"severity": 2})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let range = format!("/api/allergies?from={}&to={}", day(-7), day(0));
    let (s, journal, _) = app.call(Method::GET, &range, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{journal}");
    let entries = journal["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["severity"], 2);
    assert_eq!(entries[0]["symptoms"], json!([]));
    assert_eq!(entries[0]["note"], Value::Null);
    let pollen = journal["pollen"].as_array().unwrap();
    assert_eq!(pollen.len(), 2, "prévision du lendemain non enregistrée : {pollen:?}");
    assert_eq!(pollen[1]["date"], day(0));
    assert_eq!(pollen[1]["levels"]["birch"], 120.0);

    let (_, other, _) = app.call(Method::GET, &range, Some(&admin), None).await;
    assert_eq!(other["entries"], json!([]), "journal propre à chaque compte");
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/allergies/{}", day(0)),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/allergies?from={}&to={}", day(0), day(-1)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/allergies?from={}&to={}", day(-400), day(0)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, journal, _) = app.call(Method::GET, &range, Some(&viewer), None).await;
    assert_eq!(journal["entries"], json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn network_scan_is_limited_to_admins_and_allowed_networks(pool: PgPool) {
    // 192.0.2.0/24 (documentation) : aucune machine ne répond.
    let app = setup_with(pool, &[("ALLOWED_NETWORKS", "192.168.1.0/24,192.0.2.0/24")]).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app.call(Method::GET, "/api/network/scan", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&viewer),
            Some(json!({"target": "192.0.2.10"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, body, _) = app.call(Method::GET, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(body["scan"].is_null());
    // Réseau du broker MQTT (192.168.1.171) en premier.
    assert_eq!(body["suggestions"], json!(["192.168.1.0/24", "192.0.2.0/24"]));
    assert_eq!(body["max_hosts"], 1024);

    for target in ["8.8.8.8", "127.0.0.1", "10.0.0.0/8", "192.0.2.50-10", "pas une adresse"] {
        let (s, body, _) = app
            .call(
                Method::POST,
                "/api/network/scan",
                Some(&admin),
                Some(json!({ "target": target })),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{target} : {body}");
        assert_eq!(body["error"]["fields"][0]["field"], "target");
    }

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.10-12"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["state"], "running");
    assert_eq!(body["total"], 3);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.20"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _, _) = app.call(Method::DELETE, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, body, _) = app.call(Method::GET, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(body["scan"]["state"], "cancelled");
    assert_eq!(body["scan"]["target"], "192.0.2.10-12");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.20"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    app.call(Method::DELETE, "/api/network/scan", Some(&admin), None).await;
}

const BRIDGE_TOKEN: &str = "jeton-du-pont-matter-pour-les-tests-0123";

#[sqlx::test(migrations = "./migrations")]
async fn matter_bridge_is_limited_to_exposed_devices(pool: PgPool) {
    let app = setup_with(pool, &[("MATTER_BRIDGE_TOKEN", BRIDGE_TOKEN)]).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, _) = app.bridge(Method::GET, "/api/bridge/snapshot", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton requis");
    let (s, _) = app
        .bridge(
            Method::GET,
            "/api/bridge/snapshot",
            Some("mauvais-jeton-0123456789-abcdefghij"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton incorrect");
    let (s, _, _) = app.call(Method::GET, "/api/bridge/snapshot", Some(&admin), None).await;
    assert_eq!(
        s,
        StatusCode::UNAUTHORIZED,
        "une session ne remplace pas le jeton du pont"
    );

    let switch_config = |topic: &str| {
        json!({
            "command_topic": format!("cmnd/{topic}/POWER"), "payload_on": "ON", "payload_off": "OFF",
            "state_topic": format!("stat/{topic}/POWER"), "state_format": "text",
            "state_on": ["ON"], "state_off": ["OFF"]
        })
    };
    let (s, plug, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise salon", "kind": "switch", "config": switch_config("salon")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plug}");
    let plug = plug["id"].as_str().unwrap().to_string();
    let (_, hidden, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise garage", "kind": "switch", "config": switch_config("garage")})),
        )
        .await;
    let hidden = hidden["id"].as_str().unwrap().to_string();
    let (s, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Volet chambre", "kind": "shutter",
                "capabilities": {"open": true, "close": true, "stop": true, "position": true},
                "config": {
                    "command_topic": "volet/chambre/set",
                    "payloads": {"open": "open", "close": "close", "stop": "stop", "position": "{{position}}"}
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shutter}");
    let shutter = shutter["id"].as_str().unwrap().to_string();
    let sensor = app
        .create_sensor(
            &admin,
            "maison/salon",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await
        .to_string();
    processor::process_message(
        &app.state,
        inbound("maison/salon", r#"{"temperature":21.5,"humidity":48}"#, false),
    )
    .await;

    // Exposition : équipements existants uniquement, réservée aux administrateurs.
    let exposure = json!({"expose_house_modes": true, "devices": [plug, shutter, sensor]});
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&viewer),
            Some(exposure.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&admin),
            Some(json!({"devices": [Uuid::new_v4()]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/matter", Some(&admin), Some(exposure))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let (s, snap) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{snap}");
    assert_eq!(snap["house_mode"], "home");
    assert_eq!(snap["expose_house_modes"], true);
    let devices = snap["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 3, "{snap}");
    let by_id = |id: &str| devices.iter().find(|d| d["id"] == id).unwrap().clone();
    assert_eq!(by_id(&plug)["kind"], "switch");
    assert_eq!(by_id(&shutter)["kind"], "shutter");
    assert_eq!(by_id(&shutter)["capabilities"]["position"], true);
    let salon = by_id(&sensor);
    assert_eq!(salon["kind"], "sensor");
    assert_eq!(salon["temperature"], 21.5);
    assert_eq!(salon["humidity"], 48.0);
    assert_eq!(salon["reachable"], true);

    // Commandes : mêmes protections que depuis l'interface, équipements exposés seulement.
    let plug_uri = format!("/api/bridge/devices/{plug}/commands");
    let (s, _) = app
        .bridge(
            Method::POST,
            &plug_uri,
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut");
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, cmd) = app
        .bridge(
            Method::POST,
            &plug_uri,
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["source"], "matter");
    let (s, cmd) = app
        .bridge(
            Method::POST,
            &format!("/api/bridge/devices/{shutter}/commands"),
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "set_position", "value": 40})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    let (s, _) = app
        .bridge(
            Method::POST,
            &format!("/api/bridge/devices/{hidden}/commands"),
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "équipement non exposé");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("cmnd/salon/POWER".to_string(), "ON".to_string()),
            ("volet/chambre/set".to_string(), "40".to_string())
        ]
    );
    processor::process_message(&app.state, inbound("stat/salon/POWER", "ON", false)).await;
    let (_, snap) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    let reported = snap["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == plug)
        .unwrap()["on"]
        .clone();
    assert_eq!(reported, true, "état rapporté par le module");

    // Mode de la maison : journalisé avec la source « matter ».
    let (s, house) = app
        .bridge(
            Method::PUT,
            "/api/bridge/house",
            Some(BRIDGE_TOKEN),
            Some(json!({"mode": "away"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{house}");
    assert_eq!(app.state.house.get().changed_by, "matter");
    app.call(
        Method::PUT,
        "/api/settings/matter",
        Some(&admin),
        Some(json!({"expose_house_modes": false, "devices": [plug]})),
    )
    .await;
    let (s, _) = app
        .bridge(
            Method::PUT,
            "/api/bridge/house",
            Some(BRIDGE_TOKEN),
            Some(json!({"mode": "home"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "modes non exposés");

    // Compte rendu du pont : QR code d'appairage pour les administrateurs.
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["configured"], true);
    assert_eq!(status["online"], false);
    let report = json!({
        "version": "0.1.0", "commissioned": false, "endpoints": 1,
        "pairing": {"qr": "MT:Y.K90AFN00KA0648G00", "manual": "34970112332"}, "fabrics": []
    });
    let (s, _) = app
        .bridge(Method::PUT, "/api/bridge/status", Some(BRIDGE_TOKEN), Some(report))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["online"], true);
    assert!(status["qr_svg"].as_str().unwrap().contains("<svg"));
    let (s, _, _) = app.call(Method::GET, "/api/matter", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let report = json!({
        "version": "0.1.0", "commissioned": true, "endpoints": 1,
        "fabrics": [{"vendor_id": 0x1217, "label": ""}]
    });
    app.bridge(Method::PUT, "/api/bridge/status", Some(BRIDGE_TOKEN), Some(report))
        .await;
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert!(status["qr_svg"].is_null(), "plus d'appairage une fois associé");
    assert_eq!(status["ecosystems"], json!(["Amazon Alexa"]));
}

#[sqlx::test(migrations = "./migrations")]
async fn matter_bridge_routes_are_disabled_without_token(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let admin = app.admin().await;
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["configured"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn configuration_is_exported_and_imported(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let post = |uri: &'static str, body: Value| app.call(Method::POST, uri, Some(&admin), Some(body));

    // Configuration de départ.
    let (s, room, _) = post("/api/rooms", json!({"name": "Salon", "icon": "sofa"})).await;
    assert_eq!(s, StatusCode::CREATED, "{room}");
    let room_id = room["id"].as_str().unwrap().to_string();
    let sensor = app
        .create_sensor(&admin, "maison/salon", json!({"format": "auto"}))
        .await;
    let (s, body, _) = app
        .call(
            Method::PUT,
            &format!("/api/devices/{sensor}"),
            Some(&admin),
            Some(json!({"name": "Capteur salon", "kind": "sensor", "room_id": room_id})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    sqlx::query(
        "INSERT INTO measurements (device_id, kind, ts, value, unit) VALUES ($1, 'temperature', now(), 21.5, '°C')",
    )
    .bind(sensor)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, cam, _) = post(
        "/api/cameras",
        json!({"name": "Entrée", "stream_url": "rtsp://admin:SuperSecret42@192.168.1.196:554/stream1",
            "motion_detection": true, "motion_sensitivity": 70}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let cam_id = cam["id"].as_str().unwrap().to_string();
    let (s, rule, _) = post(
        "/api/alert-rules",
        json!({"name": "Salon trop froid", "kind": "temperature_low", "device_id": sensor, "threshold": 17}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id = rule["id"].as_str().unwrap().to_string();
    let (s, body, _) = post(
        "/api/automations",
        json!({"name": "Froid au salon", "enabled": true, "definition": {
            "trigger": {"type": "measurement", "device_id": sensor, "kind": "temperature", "op": "<", "value": 17.0},
            "actions": [{"type": "log_event", "message": "Il fait froid"}]
        }}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (s, plan, _) = post("/api/floor-plans", json!({"name": "Rez-de-chaussée"})).await;
    assert_eq!(s, StatusCode::CREATED, "{plan}");
    let plan_id = plan["id"].as_str().unwrap().to_string();
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/floor-plans/{plan_id}"),
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": sensor, "x": 0.3, "y": 0.4}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(100 * 1024, 7);
    let req = Request::builder()
        .method(Method::PUT)
        .uri(format!("/api/floor-plans/{plan_id}/image"))
        .header(header::HOST, "dashboard.local")
        .header(header::COOKIE, &admin)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(png.clone()))
        .unwrap();
    assert_eq!(app.router.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/password",
            Some(&admin),
            Some(json!({"password": "mqtt-secret-1"})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(json!({"temperature_min": 18.5})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/weather",
            Some(&admin),
            Some(json!({"latitude": 48.85, "longitude": 2.35})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body, _) = post(
        "/api/automations",
        json!({"name": "Volets au lever", "enabled": true, "definition": {
            "trigger": {"type": "sun", "event": "sunrise"},
            "actions": [{"type": "log_event", "message": "Bonjour"}]
        }}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    // Export : réservé aux administrateurs, sans secrets par défaut.
    let (s, _, _) = app
        .call(Method::POST, "/api/config/export", Some(&viewer), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, file, _) = post("/api/config/export", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{file}");
    assert_eq!(file["format"], "smart-home-dashboard/config");
    assert!(file.get("secrets").is_none());
    assert!(!file.to_string().contains("SuperSecret42"));
    assert_eq!(file["settings"]["comfort"]["temperature_min"], 18.5);
    assert_eq!(file["devices"][0]["bindings"][0]["topic"], "maison/salon");
    assert_eq!(file["cameras"][0]["stream_url"], "rtsp://192.168.1.196:554/stream1");
    assert_eq!(file["cameras"][0]["motion_detection"], true);
    assert_eq!(file["floor_plans"][0]["image"]["content_type"], "image/png");
    let (s, body, _) = post("/api/config/export", json!({"passphrase": "court"})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, file, _) = post("/api/config/export", json!({"passphrase": "phrase-de-passe-solide"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(file["secrets"]["kdf"], "argon2id-v19-m19456-t2-p1");
    for secret in ["SuperSecret42", "mqtt-secret-1"] {
        assert!(!file.to_string().contains(secret), "{secret} chiffré");
    }

    // Modifications après l'export.
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/rooms/{room_id}"),
            Some(&admin),
            Some(json!({"name": "Séjour"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/alert-rules/{rule_id}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app
        .call(Method::DELETE, &format!("/api/cameras/{cam_id}"), Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.call(Method::DELETE, "/api/mqtt/password", Some(&admin), None).await;
    // Position effacée : les scénarios liés au soleil la retrouvent à l'import.
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/weather", Some(&admin), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let added = app
        .create_sensor(&admin, "maison/garage", json!({"format": "auto"}))
        .await;

    // Aperçu : rien n'est modifié, les secrets restent verrouillés.
    let (s, report, _) = post("/api/config/import", json!({"file": file, "dry_run": true})).await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["secrets"], "locked");
    assert_eq!(report["sections"]["devices"]["updated"], 1);
    assert_eq!(report["sections"]["devices"]["deleted"], 1);
    assert_eq!(report["sections"]["devices"]["deleted_names"], json!(["Capteur test"]));
    assert_eq!(report["sections"]["alert_rules"]["created"], 1);
    assert_eq!(report["sections"]["cameras"]["created"], 1);
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM devices")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(devices, 2, "aperçu sans effet");
    let (s, body, _) = post(
        "/api/config/import",
        json!({"file": file, "passphrase": "mauvaise phrase de passe"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "passphrase");

    // Import en remplacement, avec les secrets.
    let (s, report, _) = post(
        "/api/config/import",
        json!({"file": file, "passphrase": "phrase-de-passe-solide"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["secrets"], "unlocked");
    let (_, rooms, _) = app.call(Method::GET, "/api/rooms", Some(&admin), None).await;
    assert_eq!(rooms[0]["id"], room_id.as_str());
    assert_eq!(rooms[0]["name"], "Salon");
    let (_, devices, _) = app.call(Method::GET, "/api/devices", Some(&admin), None).await;
    assert_eq!(devices.as_array().unwrap().len(), 1);
    assert_eq!(devices[0]["id"], sensor.to_string());
    assert!(!devices.to_string().contains(&added.to_string()));
    let history: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(sensor)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(history, 1, "historique conservé");
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    assert!(rules.as_array().unwrap().iter().any(|r| r["id"] == rule_id.as_str()));
    let (_, cams, _) = app.call(Method::GET, "/api/cameras", Some(&admin), None).await;
    assert_eq!(cams[0]["id"], cam_id.as_str());
    assert_eq!(cams[0]["has_credentials"], true);
    assert_eq!(cams[0]["motion_detection"], true);
    assert_eq!(cams[0]["motion_sensitivity"], 70);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["mqtt_password_source"], "interface");
    assert_eq!(settings["comfort"]["temperature_min"], 18.5);
    assert!(report["warnings"].as_array().unwrap().is_empty(), "{report}");
    let (_, automations, _) = app.call(Method::GET, "/api/automations", Some(&admin), None).await;
    assert_eq!(automations.as_array().unwrap().len(), 2);
    assert!(
        automations.as_array().unwrap().iter().all(|a| a["enabled"] == true),
        "{automations}"
    );
    let image: Vec<u8> = sqlx::query_scalar("SELECT image FROM floor_plans WHERE id = $1::uuid")
        .bind(&plan_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(image, png);

    // Fusion : une autre pièce du même nom bloque l'import ; le remplacement passe.
    app.call(Method::DELETE, &format!("/api/rooms/{room_id}"), Some(&admin), None)
        .await;
    let (s, _, _) = post("/api/rooms", json!({"name": "Salon"})).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, body, _) = post(
        "/api/config/import",
        json!({"file": file, "mode": "merge", "sections": ["rooms"]}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "rooms.0.name");
    let (s, report, _) = post("/api/config/import", json!({"file": file, "sections": ["rooms"]})).await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["sections"].as_object().unwrap().len(), 1);
    let (_, rooms, _) = app.call(Method::GET, "/api/rooms", Some(&admin), None).await;
    assert_eq!(rooms.as_array().unwrap().len(), 1);
    assert_eq!(rooms[0]["id"], room_id.as_str());

    // Fichier étranger, lecteur.
    let (s, _, _) = post("/api/config/import", json!({"file": {"format": "autre", "version": 1}})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/config/import",
            Some(&viewer),
            Some(json!({"file": file, "dry_run": true})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn display_device_personalization_is_saved_per_device(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let id = Uuid::new_v4();
    let uri = format!("/api/display-devices/{id}");

    // Inconnu tant que l'appareil n'a rien enregistré.
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Un lecteur enregistre la personnalisation de son appareil...
    let prefs = json!({"shd-theme": "dark", "shd-overview-layout": "{\"version\":1,\"widgets\":[]}"});
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": " Tablette cuisine ", "prefs": prefs})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Tablette cuisine");
    assert_eq!(body["prefs"], prefs);
    let revision = body["updated_at"].clone();

    // ... retrouvée telle quelle (à l'ouverture : dernière utilisation), puis remplacée entièrement.
    let (_, saved, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    let (s, body, _) = app
        .call(Method::GET, &format!("{uri}?seen=true"), Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((&body["prefs"], &body["updated_at"]), (&prefs, &revision));
    assert_eq!(saved["last_seen_at"], revision, "simple lecture");
    assert_ne!(body["last_seen_at"], revision);
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": "Tablette cuisine", "prefs": {"shd-style": "geek"}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["prefs"], json!({"shd-style": "geek"}));
    assert_ne!(body["updated_at"], revision);

    // Liste des appareils, sans leurs préférences.
    let (s, list, _) = app.call(Method::GET, "/api/display-devices", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.to_string());
    assert!(list[0].get("prefs").is_none());

    // Clés du stockage du navigateur seulement.
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": "Tablette cuisine", "prefs": {"token": "x"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "prefs");

    // Mode kiosque sans compte : lecture seule.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"anonymous_read": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app.call(Method::GET, &uri, None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["prefs"], json!({"shd-style": "geek"}));
    let (s, _, _) = app
        .call(
            Method::PUT,
            &uri,
            None,
            Some(json!({"name": "Tablette cuisine", "prefs": {}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app.call(Method::GET, "/api/display-devices", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Suppression réservée aux administrateurs.
    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
