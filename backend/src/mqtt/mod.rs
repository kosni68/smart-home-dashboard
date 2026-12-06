//! Service MQTT : connexion au broker (existant ou intégré selon le mode),
//! reconnexion progressive, abonnements dynamiques et transmission des
//! messages au pipeline capteurs.
//!
//! Les messages reçus sont placés dans une file bornée (`INBOUND_CAPACITY`).
//! Si le traitement ne suit pas, les nouveaux messages sont **abandonnés** et
//! comptés (`messages_dropped`) : la boucle réseau n'est jamais bloquée et la
//! mémoire reste bornée.

pub mod backoff;
pub mod broker;
pub mod diagnostics;
pub mod discovery;
pub mod rpc;
pub mod topic;

use std::{
    collections::BTreeSet,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use rumqttc::{AsyncClient, ConnectReturnCode, ConnectionError, Event, MqttOptions, Packet, QoS, SubscribeFilter};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use self::backoff::Backoff;
use crate::{
    config::Secret,
    crypto,
    events::{Category, NewEvent, Severity},
    settings::MqttMode,
    state::AppState,
};

pub const INBOUND_CAPACITY: usize = 1024;
pub const PASSWORD_SECRET_KEY: &str = "mqtt.password";
/// Délai minimal entre deux tentatives après un refus d'identifiants, pour ne
/// pas déclencher de protection anti-bruteforce côté broker.
const AUTH_FAILURE_DELAY: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MqttState {
    Disabled,
    NotConfigured,
    Connecting,
    Connected,
    Disconnected,
    AuthFailed,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PasswordSource {
    None,
    Environment,
    Interface,
    /// Compte du tableau de bord sur le broker intégré.
    Generated,
}

#[derive(Debug, Clone, Serialize)]
pub struct MqttStatus {
    pub state: MqttState,
    pub broker: Option<String>,
    pub username: Option<String>,
    pub password_source: PasswordSource,
    pub detail: Option<String>,
    pub connected_since: Option<DateTime<Utc>>,
    pub last_connected_at: Option<DateTime<Utc>>,
    pub last_disconnected_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub reconnect_attempts: u32,
    pub next_retry_at: Option<DateTime<Utc>>,
    pub messages_received: u64,
    pub messages_dropped: u64,
    pub last_message_at: Option<DateTime<Utc>>,
    pub subscriptions: Vec<String>,
    /// Mode mixte : pont du broker intégré vers le broker externe connecté
    /// (`None` tant que son état n'est pas connu).
    pub bridge_connected: Option<bool>,
}

impl Default for MqttStatus {
    fn default() -> Self {
        Self {
            state: MqttState::NotConfigured,
            broker: None,
            username: None,
            password_source: PasswordSource::None,
            detail: None,
            connected_since: None,
            last_connected_at: None,
            last_disconnected_at: None,
            last_error: None,
            last_error_at: None,
            reconnect_attempts: 0,
            next_retry_at: None,
            messages_received: 0,
            messages_dropped: 0,
            last_message_at: None,
            subscriptions: Vec::new(),
            bridge_connected: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InboundMessage {
    pub topic: String,
    pub payload: Vec<u8>,
    pub retained: bool,
    pub qos: u8,
    pub received_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MqttControl {
    /// Paramètres de connexion modifiés : reconnexion complète.
    Reconfigure,
    /// Liaisons modifiées : mise à jour des abonnements.
    Resubscribe,
    /// Scan de découverte : mise à jour des abonnements, et nouvelle
    /// souscription à `#` s'il l'était déjà (explorateur ouvert) pour que le
    /// broker renvoie les messages retenus.
    Rescan,
}

#[derive(Clone)]
pub struct MqttHandle {
    status: Arc<RwLock<MqttStatus>>,
    control: mpsc::Sender<MqttControl>,
    client: Arc<RwLock<Option<AsyncClient>>>,
    received: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
}

impl MqttHandle {
    pub fn new() -> (Self, mpsc::Receiver<MqttControl>) {
        let (control, rx) = mpsc::channel(16);
        let handle = Self {
            status: Arc::new(RwLock::new(MqttStatus::default())),
            control,
            client: Arc::new(RwLock::new(None)),
            received: Arc::new(AtomicU64::new(0)),
            dropped: Arc::new(AtomicU64::new(0)),
        };
        (handle, rx)
    }

    pub fn status(&self) -> MqttStatus {
        let mut status = self.status.read().expect("verrou MQTT").clone();
        status.messages_received = self.received.load(Ordering::Relaxed);
        status.messages_dropped = self.dropped.load(Ordering::Relaxed);
        status
    }

    fn update(&self, f: impl FnOnce(&mut MqttStatus)) {
        f(&mut self.status.write().expect("verrou MQTT"));
    }

    pub fn request_reconfigure(&self) {
        let _ = self.control.try_send(MqttControl::Reconfigure);
    }

    pub fn request_resubscribe(&self) {
        let _ = self.control.try_send(MqttControl::Resubscribe);
    }

    pub fn request_rescan(&self) {
        let _ = self.control.try_send(MqttControl::Rescan);
    }

    pub fn is_connected(&self) -> bool {
        self.status.read().expect("verrou MQTT").state == MqttState::Connected
    }

    /// Publie un message sur le broker (utilisé par les commandes d'équipements).
    pub async fn publish(&self, topic: &str, payload: Vec<u8>, qos: u8, retain: bool) -> Result<(), String> {
        if !self.is_connected() {
            return Err("broker MQTT non connecté".into());
        }
        let client = self
            .client
            .read()
            .expect("verrou MQTT")
            .clone()
            .ok_or("client MQTT indisponible")?;
        let qos = match qos {
            0 => QoS::AtMostOnce,
            1 => QoS::AtLeastOnce,
            _ => QoS::ExactlyOnce,
        };
        match tokio::time::timeout(Duration::from_secs(5), client.publish(topic, qos, retain, payload)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(format!("envoi impossible : {e}")),
            Err(_) => Err("délai d'envoi dépassé".into()),
        }
    }
}

/// Paramètres de connexion effectifs (base de données + environnement).
#[derive(Debug, Clone)]
pub struct EffectiveConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<Secret>,
    pub password_source: PasswordSource,
    pub client_id: String,
    pub keep_alive: u16,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
    /// Broker intégré inutilisable (hors Docker) : raison affichée.
    pub unavailable: Option<String>,
    /// Mode mixte : topic de l'état du pont vers le broker externe.
    pub bridge_state_topic: Option<String>,
}

impl EffectiveConfig {
    pub fn broker(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Indique pourquoi la connexion ne peut pas être tentée.
    pub fn readiness(&self) -> Result<(), String> {
        if !self.enabled {
            return Err("connexion MQTT désactivée dans la configuration".into());
        }
        if let Some(reason) = &self.unavailable {
            return Err(reason.clone());
        }
        if self.host.trim().is_empty() {
            return Err("hôte du broker non configuré (MQTT_HOST ou page Configuration)".into());
        }
        if self.username.is_some() && self.password.is_none() {
            return Err(
                "mot de passe MQTT manquant : définissez MQTT_PASSWORD dans le fichier .env \
                        ou saisissez-le dans Configuration > MQTT"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Broker du tableau de bord selon le mode : existant, ou intégré (modes
/// interne et mixte).
pub async fn effective_config(state: &AppState) -> EffectiveConfig {
    match state.settings.get().mqtt.mode {
        MqttMode::External => external_config(state).await,
        MqttMode::Internal | MqttMode::Mixed => internal_config(state).await,
    }
}

/// Broker existant : paramètres de Configuration › MQTT.
pub async fn external_config(state: &AppState) -> EffectiveConfig {
    let s = state.settings.get().mqtt;
    let (password, password_source) = external_password(state).await;
    EffectiveConfig {
        enabled: s.enabled,
        host: s.host,
        port: s.port,
        username: s.username.filter(|u| !u.is_empty()),
        password,
        password_source,
        client_id: s.client_id,
        keep_alive: s.keep_alive_seconds,
        reconnect_min: Duration::from_secs(s.reconnect_min_seconds.into()),
        reconnect_max: Duration::from_secs(s.reconnect_max_seconds.into()),
        unavailable: None,
        bridge_state_topic: None,
    }
}

/// Broker intégré, joint sur le réseau Docker avec le compte généré.
pub async fn internal_config(state: &AppState) -> EffectiveConfig {
    let s = state.settings.get().mqtt;
    let env = &state.config.mqtt;
    let password = match broker::dashboard_password(state).await {
        Ok(p) => Some(p),
        Err(err) => {
            tracing::warn!(error = %err, "mot de passe du broker intégré illisible");
            None
        }
    };
    EffectiveConfig {
        enabled: s.enabled,
        host: env.broker_host.clone(),
        port: broker::INTERNAL_PORT,
        username: Some(broker::DASHBOARD_USERNAME.into()),
        password,
        password_source: PasswordSource::Generated,
        unavailable: env.broker_config_dir.is_none().then(|| {
            "broker intégré indisponible : MQTT_BROKER_CONFIG_DIR non défini (déploiement Docker requis)".into()
        }),
        bridge_state_topic: (s.mode == MqttMode::Mixed).then(|| broker::bridge_state_topic(&s)),
        client_id: s.client_id,
        keep_alive: s.keep_alive_seconds,
        reconnect_min: Duration::from_secs(s.reconnect_min_seconds.into()),
        reconnect_max: Duration::from_secs(s.reconnect_max_seconds.into()),
    }
}

/// Mot de passe du broker existant : saisi dans l'interface, sinon MQTT_PASSWORD.
pub async fn external_password(state: &AppState) -> (Option<Secret>, PasswordSource) {
    match crypto::get_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY).await {
        Ok(Some(p)) => (Some(Secret::new(p)), PasswordSource::Interface),
        Ok(None) => env_password(state),
        Err(err) => {
            tracing::warn!(error = %err, "mot de passe MQTT enregistré illisible, utilisation de MQTT_PASSWORD");
            env_password(state)
        }
    }
}

fn env_password(state: &AppState) -> (Option<Secret>, PasswordSource) {
    match &state.config.mqtt.password {
        Some(p) => (Some(p.clone()), PasswordSource::Environment),
        None => (None, PasswordSource::None),
    }
}

fn build_options(cfg: &EffectiveConfig, client_id: String) -> MqttOptions {
    let mut opts = MqttOptions::new(client_id, cfg.host.clone(), cfg.port);
    opts.set_keep_alive(Duration::from_secs(cfg.keep_alive.max(5).into()));
    opts.set_clean_session(true);
    // Messages entrants jusqu'à 2 Mo : un message retenu plus volumineux
    // (photo publiée sur MQTT, liste d'appareils Zigbee2MQTT) reçu lors d'un
    // scan de découverte fermerait la connexion à chaque nouvelle tentative.
    opts.set_max_packet_size(2 * 1024 * 1024, 64 * 1024);
    if let Some(user) = &cfg.username {
        let password = cfg
            .password
            .as_ref()
            .map(|p| p.expose().to_string())
            .unwrap_or_default();
        opts.set_credentials(user.clone(), password);
    }
    opts
}

fn unique_client_id(base: &str, suffix: &str) -> String {
    format!("{base}-{suffix}-{}", &crypto::random_token()[..6])
}

/// Traduit une erreur rumqttc en message compréhensible (sans secret).
pub fn describe_error(err: &ConnectionError) -> (MqttState, String) {
    match err {
        ConnectionError::ConnectionRefused(code) => match code {
            ConnectReturnCode::BadUserNamePassword => (
                MqttState::AuthFailed,
                "identifiant ou mot de passe refusé par le broker".into(),
            ),
            ConnectReturnCode::NotAuthorized => (MqttState::AuthFailed, "client non autorisé par le broker".into()),
            ConnectReturnCode::BadClientId => (
                MqttState::Disconnected,
                "identifiant client refusé par le broker".into(),
            ),
            ConnectReturnCode::ServiceUnavailable => (MqttState::Disconnected, "broker indisponible".into()),
            other => (
                MqttState::Disconnected,
                format!("connexion refusée par le broker ({other:?})"),
            ),
        },
        ConnectionError::Io(io) => (MqttState::Disconnected, format!("erreur réseau : {io}")),
        ConnectionError::NetworkTimeout => (MqttState::Disconnected, "délai de connexion au broker dépassé".into()),
        ConnectionError::FlushTimeout => (MqttState::Disconnected, "délai d'envoi au broker dépassé".into()),
        other => (MqttState::Disconnected, other.to_string()),
    }
}

/// Filtres à souscrire : liaisons des capteurs, topics d'état des
/// équipements, filtres de diagnostic et découverte automatique (`#` le
/// temps d'un scan, `#` et `$SYS/#` tant que l'explorateur est ouvert), état
/// du pont en mode mixte, réponses aux requêtes RPC des modules Shelly.
pub fn desired_filters(state: &AppState) -> BTreeSet<String> {
    let mqtt = state.settings.get().mqtt;
    let mut filters: BTreeSet<String> = state.sensors.subscription_filters().into_iter().collect();
    filters.insert(rpc::response_topic());
    if mqtt.mode == MqttMode::Mixed {
        filters.insert(broker::bridge_state_topic(&mqtt));
    }
    filters.extend(state.devices.state_topics());
    filters.extend(state.climate.subscription_topics());
    filters.extend(mqtt.discovery_filters);
    if mqtt.auto_discovery {
        filters.extend(discovery::permanent_filters(&mqtt.ha_discovery_prefix));
    }
    if state.discovery.scanning() || state.diagnostics.listening() {
        filters.insert("#".into());
    }
    if state.diagnostics.listening() {
        // Statistiques du broker, non couvertes par `#`.
        filters.insert("$SYS/#".into());
    }
    filters
}

enum Outcome {
    Shutdown,
    Reconfigure,
}

pub async fn run_mqtt_service(
    state: AppState,
    mut control: mpsc::Receiver<MqttControl>,
    inbound: mpsc::Sender<InboundMessage>,
    shutdown: CancellationToken,
) {
    let mut last_reason: Option<String> = None;
    loop {
        // Comptes et pont du broker intégré, à jour avant la connexion.
        if let Err(err) = broker::sync(&state).await {
            tracing::warn!(erreur = %format!("{err:#}"), "configuration du broker MQTT intégré impossible");
            state.events.warn(
                Category::Mqtt,
                "mqtt",
                format!("Configuration du broker MQTT intégré impossible : {err:#}"),
            );
        }
        let cfg = effective_config(&state).await;
        if let Err(reason) = cfg.readiness() {
            state.mqtt.update(|s| {
                *s = MqttStatus {
                    state: if cfg.enabled {
                        MqttState::NotConfigured
                    } else {
                        MqttState::Disabled
                    },
                    broker: (!cfg.host.is_empty()).then(|| cfg.broker()),
                    username: cfg.username.clone(),
                    password_source: cfg.password_source,
                    detail: Some(reason.clone()),
                    last_connected_at: s.last_connected_at,
                    last_message_at: s.last_message_at,
                    ..MqttStatus::default()
                };
            });
            state.hub.publish("mqtt_status", &state.mqtt.status());
            if last_reason.as_deref() != Some(reason.as_str()) {
                tracing::warn!(raison = %reason, "connexion MQTT non tentée");
                last_reason = Some(reason.clone());
            }
            tokio::select! {
                _ = shutdown.cancelled() => return,
                msg = control.recv() => match msg {
                    None => return,
                    Some(_) => continue,
                },
            }
        }
        last_reason = None;
        match run_connection(&state, &cfg, &mut control, &inbound, &shutdown).await {
            Outcome::Shutdown => return,
            Outcome::Reconfigure => {
                tracing::info!("reconfiguration de la connexion MQTT");
                continue;
            }
        }
    }
}

async fn run_connection(
    state: &AppState,
    cfg: &EffectiveConfig,
    control: &mut mpsc::Receiver<MqttControl>,
    inbound: &mpsc::Sender<InboundMessage>,
    shutdown: &CancellationToken,
) -> Outcome {
    let handle = &state.mqtt;
    let (client, mut eventloop) = AsyncClient::new(build_options(cfg, unique_client_id(&cfg.client_id, "app")), 64);
    *handle.client.write().expect("verrou MQTT") = Some(client.clone());
    handle.update(|s| {
        s.state = MqttState::Connecting;
        s.broker = Some(cfg.broker());
        s.username = cfg.username.clone();
        s.password_source = cfg.password_source;
        s.detail = None;
        s.reconnect_attempts = 0;
        s.next_retry_at = None;
        s.subscriptions.clear();
        s.bridge_connected = None;
    });
    state.hub.publish("mqtt_status", &handle.status());
    tracing::info!(broker = %cfg.broker(), "connexion au broker MQTT");

    let mut backoff = Backoff::new(cfg.reconnect_min, cfg.reconnect_max);
    let mut subscribed: BTreeSet<String> = BTreeSet::new();
    let mut connected = false;
    let mut last_reported_error: Option<String> = None;
    let mut last_drop_warning: Option<Instant> = None;

    let outcome = loop {
        tokio::select! {
            _ = shutdown.cancelled() => break Outcome::Shutdown,
            ctrl = control.recv() => match ctrl {
                None => break Outcome::Shutdown,
                Some(MqttControl::Reconfigure) => break Outcome::Reconfigure,
                Some(MqttControl::Resubscribe) => {
                    if connected {
                        sync_subscriptions(state, &client, &mut subscribed).await;
                    }
                }
                Some(MqttControl::Rescan) => {
                    if connected {
                        let replay = subscribed.contains("#");
                        sync_subscriptions(state, &client, &mut subscribed).await;
                        if replay && subscribed.contains("#") {
                            let replayed = client.subscribe("#", QoS::AtLeastOnce).await;
                            if let Err(e) = replayed {
                                tracing::warn!(erreur = %e, "nouvelle souscription à # impossible");
                            }
                        }
                    }
                }
            },
            event = eventloop.poll() => match event {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    connected = true;
                    backoff.reset();
                    last_reported_error = None;
                    subscribed.clear();
                    let now = Utc::now();
                    handle.update(|s| {
                        s.state = MqttState::Connected;
                        s.connected_since = Some(now);
                        s.last_connected_at = Some(now);
                        s.reconnect_attempts = 0;
                        s.next_retry_at = None;
                        s.detail = None;
                    });
                    state.events.emit(NewEvent::new(
                        Category::Mqtt,
                        Severity::Info,
                        "mqtt",
                        format!("Connecté au broker MQTT {}", cfg.broker()),
                    ));
                    sync_subscriptions(state, &client, &mut subscribed).await;
                    state.hub.publish("mqtt_status", &handle.status());
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    handle.received.fetch_add(1, Ordering::Relaxed);
                    if cfg.bridge_state_topic.as_deref() == Some(p.topic.as_str()) {
                        report_bridge_state(state, p.payload.as_ref() == b"1");
                    }
                    let received_at = Utc::now();
                    let msg = InboundMessage {
                        topic: p.topic.clone(),
                        payload: p.payload.to_vec(),
                        retained: p.retain,
                        qos: p.qos as u8,
                        received_at,
                    };
                    if inbound.try_send(msg).is_err() {
                        handle.dropped.fetch_add(1, Ordering::Relaxed);
                        if last_drop_warning.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                            last_drop_warning = Some(Instant::now());
                            state.events.warn(Category::Mqtt, "mqtt", "File de traitement MQTT saturée : des messages ont été abandonnés");
                        }
                    }
                    handle.update(|s| s.last_message_at = Some(received_at));
                }
                Ok(_) => {}
                Err(err) => {
                    let (kind, message) = describe_error(&err);
                    let now = Utc::now();
                    if connected {
                        state.events.warn(Category::Mqtt, "mqtt", format!("Connexion au broker MQTT perdue : {message}"));
                    } else if last_reported_error.as_deref() != Some(message.as_str()) {
                        state.events.emit(NewEvent::new(
                            Category::Mqtt,
                            if kind == MqttState::AuthFailed { Severity::Error } else { Severity::Warning },
                            "mqtt",
                            format!("Échec de connexion au broker MQTT {} : {message}", cfg.broker()),
                        ));
                    }
                    last_reported_error = Some(message.clone());
                    let was_connected = std::mem::replace(&mut connected, false);
                    let mut delay = backoff.next_delay();
                    if kind == MqttState::AuthFailed {
                        delay = delay.max(AUTH_FAILURE_DELAY);
                    }
                    handle.update(|s| {
                        s.state = kind;
                        s.connected_since = None;
                        if was_connected {
                            s.last_disconnected_at = Some(now);
                        }
                        s.last_error = Some(message.clone());
                        s.last_error_at = Some(now);
                        s.reconnect_attempts = backoff.attempts();
                        s.next_retry_at = chrono::Duration::from_std(delay).ok().map(|d| now + d);
                        s.subscriptions.clear();
                        s.bridge_connected = None;
                    });
                    state.hub.publish("mqtt_status", &handle.status());
                    tracing::warn!(erreur = %message, délai_s = delay.as_secs_f32(), "nouvelle tentative MQTT programmée");
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = shutdown.cancelled() => break Outcome::Shutdown,
                        ctrl = control.recv() => match ctrl {
                            None => break Outcome::Shutdown,
                            Some(MqttControl::Reconfigure) => break Outcome::Reconfigure,
                            Some(MqttControl::Resubscribe | MqttControl::Rescan) => {}
                        },
                    }
                    handle.update(|s| {
                        s.state = MqttState::Connecting;
                        s.next_retry_at = None;
                    });
                }
            }
        }
    };

    *handle.client.write().expect("verrou MQTT") = None;
    let _ = client.try_disconnect();
    if connected {
        handle.update(|s| {
            s.state = MqttState::Disconnected;
            s.connected_since = None;
            s.last_disconnected_at = Some(Utc::now());
        });
        state
            .events
            .info(Category::Mqtt, "mqtt", "Déconnexion volontaire du broker MQTT");
    }
    outcome
}

/// État du pont du mode mixte, annoncé par Mosquitto. Journalisé à la perte
/// du pont et à son rétablissement, pas à chaque reconnexion du tableau de bord.
fn report_bridge_state(state: &AppState, connected: bool) {
    let previous = state.mqtt.status.read().expect("verrou MQTT").bridge_connected;
    state.mqtt.update(|s| s.bridge_connected = Some(connected));
    state.hub.publish("mqtt_status", &state.mqtt.status());
    if connected && previous == Some(false) {
        state
            .events
            .info(Category::Mqtt, "mqtt", "Pont vers le broker MQTT externe rétabli");
    } else if !connected && previous != Some(false) {
        state.events.warn(
            Category::Mqtt,
            "mqtt",
            "Pont vers le broker MQTT externe déconnecté : ses modules ne sont plus relayés",
        );
    }
}

async fn sync_subscriptions(state: &AppState, client: &AsyncClient, current: &mut BTreeSet<String>) {
    let desired = desired_filters(state);
    let to_remove: Vec<String> = current.difference(&desired).cloned().collect();
    let to_add: Vec<String> = desired.difference(current).cloned().collect();
    for filter in &to_remove {
        if let Err(e) = client.unsubscribe(filter.clone()).await {
            tracing::warn!(filtre = %filter, erreur = %e, "désabonnement impossible");
        }
    }
    if !to_add.is_empty() {
        let filters = to_add.iter().map(|f| SubscribeFilter::new(f.clone(), QoS::AtLeastOnce));
        if let Err(e) = client.subscribe_many(filters).await {
            tracing::warn!(erreur = %e, "abonnement impossible");
            state
                .events
                .warn(Category::Mqtt, "mqtt", format!("Abonnement MQTT impossible : {e}"));
        }
    }
    if !to_add.is_empty() || !to_remove.is_empty() {
        tracing::info!(ajoutés = ?to_add, retirés = ?to_remove, "abonnements MQTT mis à jour");
    }
    *current = desired;
    let list: Vec<String> = current.iter().cloned().collect();
    state.mqtt.update(|s| s.subscriptions = list);
}

/// Test ponctuel de connexion (bouton « Tester » de la configuration).
pub async fn test_connection(cfg: &EffectiveConfig, timeout: Duration) -> Result<String, String> {
    if cfg.host.trim().is_empty() {
        return Err("hôte du broker non renseigné".into());
    }
    if cfg.username.is_some() && cfg.password.is_none() {
        return Err("mot de passe manquant pour l'utilisateur configuré".into());
    }
    let (client, mut eventloop) = AsyncClient::new(build_options(cfg, unique_client_id(&cfg.client_id, "test")), 10);
    let result = tokio::time::timeout(timeout, async {
        loop {
            match eventloop.poll().await {
                Ok(Event::Incoming(Packet::ConnAck(_))) => return Ok(()),
                Ok(_) => continue,
                Err(e) => return Err(describe_error(&e).1),
            }
        }
    })
    .await;
    let _ = client.try_disconnect();
    match result {
        Ok(Ok(())) => Ok(format!("Connexion réussie au broker {}", cfg.broker())),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(format!("délai de {} s dépassé", timeout.as_secs())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(host: &str, port: u16) -> EffectiveConfig {
        EffectiveConfig {
            enabled: true,
            host: host.into(),
            port,
            username: None,
            password: None,
            password_source: PasswordSource::None,
            client_id: "test".into(),
            keep_alive: 30,
            reconnect_min: Duration::from_secs(1),
            reconnect_max: Duration::from_secs(5),
            unavailable: None,
            bridge_state_topic: None,
        }
    }

    #[test]
    fn auth_refusals_are_classified() {
        let (state, msg) = describe_error(&ConnectionError::ConnectionRefused(
            ConnectReturnCode::BadUserNamePassword,
        ));
        assert_eq!(state, MqttState::AuthFailed);
        assert!(msg.contains("refusé"));
        let (state, _) = describe_error(&ConnectionError::ConnectionRefused(
            ConnectReturnCode::ServiceUnavailable,
        ));
        assert_eq!(state, MqttState::Disconnected);
    }

    #[test]
    fn readiness_requires_password_when_user_is_set() {
        let mut c = cfg("192.168.1.171", 1883);
        assert!(c.readiness().is_ok());
        c.username = Some("ha-mqtt".into());
        let err = c.readiness().unwrap_err();
        assert!(err.contains("MQTT_PASSWORD"));
        c.password = Some(Secret::new("x"));
        assert!(c.readiness().is_ok());
        c.host.clear();
        assert!(c.readiness().is_err());
        c.host = "h".into();
        c.enabled = false;
        assert!(c.readiness().is_err());
    }

    #[tokio::test]
    async fn connection_to_closed_port_fails_with_network_error() {
        // Port 1 : aucune écoute, la connexion est refusée immédiatement.
        let err = test_connection(&cfg("127.0.0.1", 1), Duration::from_secs(5))
            .await
            .unwrap_err();
        assert!(err.contains("réseau") || err.contains("délai"), "{err}");
    }

    #[test]
    fn client_ids_are_unique() {
        assert_ne!(unique_client_id("shd", "app"), unique_client_id("shd", "app"));
    }

    #[test]
    fn options_do_not_leak_password_in_debug() {
        let mut c = cfg("192.168.1.171", 1883);
        c.username = Some("ha-mqtt".into());
        c.password = Some(Secret::new("super-secret-value"));
        assert!(!format!("{c:?}").contains("super-secret-value"));
    }
}
