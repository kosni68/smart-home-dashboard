//! État partagé de l'application (services, files, configuration).

use std::{ops::Deref, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::{
    alerts::{Notification, Notifier, UiNotifier},
    auth::LoginLimiter,
    automation::{AutomationHandle, Signal},
    babyphone::BabyphoneService,
    cameras::{CameraService, mediamtx::MediaMtxClient},
    config::AppConfig,
    crypto::SecretBox,
    devices::{
        CommandPublisher, DeviceService, MqttCommandPublisher,
        climate::ClimateService,
        shelly_http::{HttpShellyClient, ShellyHttpClient},
    },
    events::{EventSink, NewEvent},
    house::HouseService,
    hub::Hub,
    matter::MatterService,
    mqtt::{MqttControl, MqttHandle, diagnostics::Diagnostics, discovery::DiscoveryService, rpc::RpcClient},
    netguard::NetworkPolicy,
    netscan::NetScanService,
    push::{PushNotifier, PushService},
    sensors::SensorRegistry,
    settings::SettingsStore,
    storage::persister::{MeasurementRow, Persister},
    totp::Challenges,
    weather::{OpenMeteo, WeatherProvider, WeatherService},
    webpush::{WebPushNotifier, WebPushService},
};

pub struct AppStateInner {
    pub config: AppConfig,
    pub db: PgPool,
    pub crypto: SecretBox,
    pub network: NetworkPolicy,
    pub netscan: NetScanService,
    pub hub: Hub,
    pub events: EventSink,
    pub settings: SettingsStore,
    pub mqtt: MqttHandle,
    pub sensors: SensorRegistry,
    pub diagnostics: Diagnostics,
    pub discovery: DiscoveryService,
    /// Requêtes RPC aux modules Shelly (réglages de la caméra du babyphone).
    pub rpc: RpcClient,
    pub persister: Persister,
    pub cameras: CameraService,
    pub devices: DeviceService,
    /// Climatiseurs (modules Faikin).
    pub climate: ClimateService,
    pub automation: AutomationHandle,
    pub house: HouseService,
    pub babyphone: BabyphoneService,
    pub weather: WeatherService,
    pub push: Arc<PushService>,
    pub web_push: Arc<WebPushService>,
    pub notifiers: Vec<Box<dyn Notifier>>,
    /// Demande une évaluation immédiate des alertes (alarme de fumée).
    pub alert_check: Notify,
    pub login_limiter: LoginLimiter,
    pub matter: MatterService,
    /// Connexions en attente du second facteur.
    pub totp_challenges: Challenges,
    pub started_at: DateTime<Utc>,
    pub shutdown: CancellationToken,
}

#[derive(Clone)]
pub struct AppState(Arc<AppStateInner>);

impl Deref for AppState {
    type Target = AppStateInner;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Extrémités de réception des files internes, consommées par les tâches de fond.
pub struct Receivers {
    pub events: mpsc::Receiver<NewEvent>,
    pub mqtt_control: mpsc::Receiver<MqttControl>,
    pub measurements: mpsc::Receiver<MeasurementRow>,
    pub automation: mpsc::Receiver<Signal>,
    pub push: mpsc::Receiver<Notification>,
    pub web_push: mpsc::Receiver<Notification>,
}

/// Dépendances remplaçables (doubles de test).
#[derive(Default)]
pub struct StateOptions {
    pub publisher: Option<Arc<dyn CommandPublisher>>,
    /// Modules Shelly pilotés en HTTP.
    pub shelly: Option<Arc<dyn ShellyHttpClient>>,
    pub weather_provider: Option<Arc<dyn WeatherProvider>>,
    pub disable_gateway: bool,
}

impl AppState {
    pub async fn build(config: AppConfig, db: PgPool, options: StateOptions) -> anyhow::Result<(Self, Receivers)> {
        let hub = Hub::new(1024);
        let (events, events_rx) = EventSink::new(hub.clone(), 2_000);
        let settings = SettingsStore::load(&db, &config).await?;
        let house = HouseService::load(&db).await?;
        let babyphone = BabyphoneService::load(&db).await?;
        let (mqtt, mqtt_rx) = MqttHandle::new();
        let (persister, measurements_rx) = Persister::new();
        let (automation, automation_rx) = AutomationHandle::new();
        let (push, push_rx) = PushService::new();
        let push = Arc::new(push);
        let (web_push, web_push_rx) = WebPushService::new();
        let web_push = Arc::new(web_push);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let publisher = options
            .publisher
            .unwrap_or_else(|| Arc::new(MqttCommandPublisher(mqtt.clone())));
        let shelly: Arc<dyn ShellyHttpClient> = match options.shelly {
            Some(client) => client,
            None => Arc::new(HttpShellyClient::new()?),
        };
        let weather_provider = options.weather_provider.unwrap_or_else(|| {
            Arc::new(OpenMeteo::new(
                http.clone(),
                &config.weather_api_base,
                &config.air_quality_api_base,
            ))
        });
        let gateway =
            (config.mediamtx.enabled && !options.disable_gateway).then(|| MediaMtxClient::new(&config.mediamtx));

        let inner = AppStateInner {
            crypto: SecretBox::new(config.secret_key.expose()),
            network: NetworkPolicy::new(config.allowed_networks.clone()),
            netscan: NetScanService::default(),
            notifiers: vec![
                Box::new(UiNotifier(hub.clone())),
                Box::new(PushNotifier(push.clone())),
                Box::new(WebPushNotifier(web_push.clone())),
            ],
            alert_check: Notify::new(),
            push,
            web_push,
            hub,
            events,
            settings,
            mqtt,
            sensors: SensorRegistry::new(),
            diagnostics: Diagnostics::default(),
            discovery: DiscoveryService::default(),
            persister,
            cameras: CameraService::new(gateway),
            rpc: RpcClient::new(publisher.clone()),
            climate: ClimateService::new(publisher.clone()),
            devices: DeviceService::new(publisher, shelly),
            automation,
            house,
            babyphone,
            weather: WeatherService::new(weather_provider, http, &config.geocoding_api_base),
            login_limiter: LoginLimiter::default(),
            matter: MatterService::default(),
            totp_challenges: Challenges::default(),
            started_at: Utc::now(),
            shutdown: CancellationToken::new(),
            db,
            config,
        };
        let state = Self(Arc::new(inner));
        state.reload_registries().await?;
        state.sensors.load_last_readings(&state.db).await?;
        state.weather.load_cache(&state.db).await;
        state.discovery.load_ignored(&state.db).await?;
        Ok((
            state,
            Receivers {
                events: events_rx,
                mqtt_control: mqtt_rx,
                measurements: measurements_rx,
                automation: automation_rx,
                push: push_rx,
                web_push: web_push_rx,
            },
        ))
    }

    /// Recharge les liaisons et équipements après une modification de
    /// configuration, puis met à jour les abonnements MQTT.
    pub async fn reload_registries(&self) -> Result<(), sqlx::Error> {
        self.sensors.reload(&self.db).await?;
        self.devices.reload(&self.db).await?;
        self.climate.reload(&self.db).await?;
        self.mqtt.request_resubscribe();
        Ok(())
    }
}
