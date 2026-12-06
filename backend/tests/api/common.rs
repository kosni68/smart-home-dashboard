//! Application de test, connexions et aides partagées par les modules de test.

pub use std::{sync::Arc, time::Duration};

pub use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
pub use chrono::Utc;
pub use futures_util::future::BoxFuture;
pub use http_body_util::BodyExt;
pub use serde_json::{Value, json};
pub use smart_home::{
    alerts, api, auth,
    config::AppConfig,
    devices::{RecordingPublisher, shelly_http::SimulatedShelly},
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
pub use sqlx::PgPool;
pub use tokio_util::sync::CancellationToken;
pub use tower::ServiceExt;
pub use uuid::Uuid;

pub const ADMIN_PASSWORD: &str = "admin-password-for-tests";
pub const VIEWER_PASSWORD: &str = "viewer-password-for-tests";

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

pub fn test_config(extra: &[(&str, &str)]) -> AppConfig {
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

pub struct TestApp {
    pub state: AppState,
    pub router: Router,
    pub publisher: Arc<RecordingPublisher>,
    /// Module Shelly 2.5 simulé : seule destination des requêtes HTTP aux volets.
    pub shelly: Arc<SimulatedShelly>,
    pub receivers: Option<Receivers>,
}

pub async fn setup_with(pool: PgPool, extra: &[(&str, &str)]) -> TestApp {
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
    let shelly = Arc::new(SimulatedShelly::default());
    let (state, receivers) = AppState::build(
        config,
        pool,
        StateOptions {
            publisher: Some(publisher.clone()),
            shelly: Some(shelly.clone()),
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
        shelly,
        receivers: Some(receivers),
    }
}

pub async fn setup(pool: PgPool) -> TestApp {
    setup_with(pool, &[]).await
}

impl TestApp {
    pub async fn call(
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

    pub async fn login(&self, username: &str, password: &str) -> String {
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
    pub async fn bridge(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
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

    pub async fn admin(&self) -> String {
        self.login("admin", ADMIN_PASSWORD).await
    }

    pub async fn viewer(&self) -> String {
        self.login("lecteur", VIEWER_PASSWORD).await
    }

    pub fn spawn_persister(&mut self) -> CancellationToken {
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

    pub async fn create_sensor(&self, cookie: &str, topic: &str, decoder: Value) -> Uuid {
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

pub fn inbound(topic: &str, payload: &str, retained: bool) -> InboundMessage {
    InboundMessage {
        topic: topic.into(),
        payload: payload.as_bytes().to_vec(),
        retained,
        qos: 0,
        received_at: Utc::now(),
    }
}

pub async fn wait_until<F: Fn() -> bool>(f: F) {
    for _ in 0..100 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
