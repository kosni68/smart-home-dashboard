//! Démarrage : connexion à la base, migrations, construction de l'état,
//! lancement des tâches de fond et du serveur HTTP, arrêt gracieux.

use std::{net::SocketAddr, time::Duration};

use anyhow::Context;
use chrono::Utc;
use tokio::sync::mpsc;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

use crate::{
    alerts, api, auth, automation, babyphone, cameras,
    config::{AppConfig, LogFormat},
    events::{self, Category, NewEvent, Severity},
    mqtt::{self, INBOUND_CAPACITY},
    push, seed,
    sensors::{SensorHealth, processor},
    state::{AppState, Receivers, StateOptions},
    storage::{self, persister, retention},
    weather, webpush,
};

pub fn init_tracing(config: &AppConfig) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,rumqttc=warn,tower_http=info"));
    let registry = tracing_subscriber::registry().with(filter);
    match config.log_format {
        LogFormat::Json => registry.with(fmt::layer().json().flatten_event(true)).init(),
        LogFormat::Pretty => registry.with(fmt::layer().compact()).init(),
    }
}

pub async fn run(config: AppConfig) -> anyhow::Result<()> {
    tracing::info!(version = crate::VERSION, adresse = %config.bind_addr, "démarrage du backend");
    let db = storage::connect(&config.database_url, config.db_max_connections).await?;
    storage::MIGRATOR.run(&db).await.context("application des migrations")?;
    auth::bootstrap_admin(&db, &config).await?;

    let bind_addr = config.bind_addr;
    let (state, receivers) = AppState::build(config, db, StateOptions::default()).await?;
    seed::apply_if_needed(&state).await?;

    let tracker = TaskTracker::new();
    spawn_background(&state, receivers, &tracker);
    state.events.emit(NewEvent::new(
        Category::System,
        Severity::Info,
        "system",
        format!("Backend démarré (version {})", crate::VERSION),
    ));

    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("écoute sur {bind_addr}"))?;
    let router = api::router(state.clone());
    let shutdown = state.shutdown.clone();
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal(shutdown.clone()))
        .await
        .context("serveur HTTP")?;

    tracing::info!("arrêt des tâches de fond");
    shutdown.cancel();
    tracker.close();
    if tokio::time::timeout(Duration::from_secs(10), tracker.wait())
        .await
        .is_err()
    {
        tracing::warn!("certaines tâches ne se sont pas arrêtées dans le délai imparti");
    }
    state.db.close().await;
    tracing::info!("arrêt terminé");
    Ok(())
}

/// Lance toutes les tâches de fond (également utilisé par les tests).
pub fn spawn_background(state: &AppState, rx: Receivers, tracker: &TaskTracker) {
    let token = state.shutdown.clone();
    let (inbound_tx, inbound_rx) = mpsc::channel(INBOUND_CAPACITY);

    tracker.spawn(events::run_event_writer(state.db.clone(), rx.events, token.clone()));
    tracker.spawn(persister::run_persister(
        state.db.clone(),
        rx.measurements,
        state.persister.stats_handle(),
        state.events.clone(),
        token.clone(),
    ));
    tracker.spawn(mqtt::run_mqtt_service(
        state.clone(),
        rx.mqtt_control,
        inbound_tx,
        token.clone(),
    ));
    tracker.spawn(processor::run_processor(state.clone(), inbound_rx, token.clone()));
    tracker.spawn(cameras::run_camera_monitor(state.clone(), token.clone()));
    tracker.spawn(cameras::recording::run_recording_watch(state.clone(), token.clone()));
    tracker.spawn(cameras::detection::run_detection(state.clone(), token.clone()));
    tracker.spawn(babyphone::run_babyphone(state.clone(), token.clone()));
    tracker.spawn(push::run_push_sender(state.clone(), rx.push, token.clone()));
    tracker.spawn(webpush::run_web_push_sender(state.clone(), rx.web_push, token.clone()));
    tracker.spawn(alerts::run_alert_evaluator(state.clone(), token.clone()));
    tracker.spawn(automation::run_engine(state.clone(), rx.automation, token.clone()));
    tracker.spawn(weather::run_weather(state.clone(), token.clone()));
    tracker.spawn(retention::run_retention(state.clone(), token.clone()));
    tracker.spawn(run_sensor_watch(state.clone(), token.clone()));
    tracker.spawn(run_command_timeouts(state.clone(), token.clone()));
    tracker.spawn(run_shelly_http_polls(state.clone(), token.clone()));
    tracker.spawn(run_settings_watch(state.clone(), token));
}

/// Relevé de l'état des volets Shelly pilotés en HTTP. Chaque tour est une
/// tâche à part : un module lent ou recherché ne retarde pas les autres
/// (un volet n'est jamais relevé deux fois en même temps).
async fn run_shelly_http_polls(state: AppState, shutdown: CancellationToken) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let state = state.clone();
                tokio::spawn(async move {
                    state.devices.poll_shelly_http(&state, std::time::Instant::now()).await;
                });
            }
            _ = shutdown.cancelled() => return,
        }
    }
}

/// Signale les changements d'état des capteurs (hors ligne, rétabli...).
async fn run_sensor_watch(state: AppState, shutdown: CancellationToken) {
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = shutdown.cancelled() => return,
        }
        for (device, previous, current, age) in state.sensors.health_transitions(Utc::now()) {
            state.hub.publish(
                "sensor_health",
                &serde_json::json!({ "device_id": device.id, "health": current }),
            );
            let Some(previous) = previous else { continue };
            let age = age.map(alerts::format_duration).unwrap_or_else(|| "?".into());
            let (severity, message) = match current {
                SensorHealth::Ok => (Severity::Info, format!("Capteur « {} » à jour", device.name)),
                SensorHealth::Stale => (
                    Severity::Warning,
                    format!("Capteur « {} » : données anciennes ({age})", device.name),
                ),
                SensorHealth::Offline => (
                    Severity::Warning,
                    format!(
                        "Capteur « {} » présumé hors ligne (dernière donnée il y a {age})",
                        device.name
                    ),
                ),
                SensorHealth::Invalid => (
                    Severity::Warning,
                    format!("Capteur « {} » : messages invalides", device.name),
                ),
                SensorHealth::NoData | SensorHealth::Disabled => continue,
            };
            if previous == SensorHealth::Disabled {
                continue;
            }
            state
                .events
                .emit(NewEvent::new(Category::Sensor, severity, "sensor", message).device(device.id));
        }
    }
}

async fn run_command_timeouts(state: AppState, shutdown: CancellationToken) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                state.devices.check_timeouts(&state).await;
                state.climate.check_timeouts(&state).await;
            }
            _ = shutdown.cancelled() => return,
        }
    }
}

/// Reconnexion MQTT lorsque les paramètres de connexion changent.
async fn run_settings_watch(state: AppState, shutdown: CancellationToken) {
    let mut rx = state.settings.subscribe();
    let mut previous = state.settings.get();
    loop {
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { return },
            _ = shutdown.cancelled() => return,
        }
        let current = state.settings.get();
        let m0 = &previous.mqtt;
        let m1 = &current.mqtt;
        if (
            m0.mode,
            m0.enabled,
            &m0.host,
            m0.port,
            &m0.username,
            &m0.client_id,
            m0.keep_alive_seconds,
            m0.reconnect_min_seconds,
            m0.reconnect_max_seconds,
        ) != (
            m1.mode,
            m1.enabled,
            &m1.host,
            m1.port,
            &m1.username,
            &m1.client_id,
            m1.keep_alive_seconds,
            m1.reconnect_min_seconds,
            m1.reconnect_max_seconds,
        ) {
            state.mqtt.request_reconfigure();
        } else if (&m0.discovery_filters, m0.auto_discovery, &m0.ha_discovery_prefix)
            != (&m1.discovery_filters, m1.auto_discovery, &m1.ha_discovery_prefix)
        {
            state.mqtt.request_resubscribe();
        }
        previous = current;
    }
}

async fn shutdown_signal(token: CancellationToken) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
        _ = token.cancelled() => {}
    }
    tracing::info!("signal d'arrêt reçu");
    token.cancel();
}
