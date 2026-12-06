//! Volets roulants Shelly de 1re génération (Shelly 2.5 en mode volet)
//! pilotés en HTTP, sans broker MQTT : le cloud Shelly et l'application
//! restent utilisables (sur ces modules, activer MQTT coupe le cloud).
//!
//! API locale du module, celle qu'appelle sa propre page web :
//! - `GET /shelly` : modèle, adresse MAC, protection par mot de passe ;
//! - `GET /status` : statut complet, dont `mac` et `rollers[<n>]` ;
//! - `GET /roller/<n>?go=open|close|stop` et
//!   `GET /roller/<n>?go=to_pos&roller_pos=<0–100>` : commande ; la réponse
//!   est l'état du volet.
//!
//! Dans `rollers[<n>]`, `state` vaut `open` ou `close` pendant une course
//! (son sens) et `stop` à l'arrêt ; `current_pos` (100 = ouvert) n'a de sens
//! que si `positioning` est vrai (volet calibré).
//!
//! Le module est reconnu par son adresse MAC, pas par son adresse IP :
//! - chaque relevé de `/status` vérifie la MAC, et chaque commande la vérifie
//!   sur `/shelly` juste avant l'envoi : une adresse redonnée par la box à un
//!   autre appareil (un autre volet compris) ne reçoit jamais de commande ;
//! - si le module ne répond plus à son adresse, il est recherché par sa MAC
//!   parmi les adresses voisines (même /24, réseaux autorisés uniquement), au
//!   plus une fois toutes les 5 minutes ; une adresse IP configurée est alors
//!   remplacée par la nouvelle.
//!
//! L'état est relevé toutes les `poll_interval_seconds` à l'arrêt, chaque
//! seconde pendant une course ou tant qu'une commande attend sa confirmation.
//! Les modules protégés par mot de passe ne sont pas pris en charge : les
//! identifiants seraient lisibles par tous les comptes dans la configuration.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use futures_util::{StreamExt, future::BoxFuture, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    DeviceRuntime, DeviceService, Report,
    shutter::{PhysicalState, ShutterCapabilities, ShutterCommand, ShutterReport},
};
use crate::{
    error::FieldError,
    events::{Category, NewEvent, Severity},
    netguard::is_valid_hostname,
    state::AppState,
};

/// Port HTTP des modules.
const HTTP_PORT: u16 = 80;
/// Relevé pendant une course ou en attente de confirmation.
const FAST_POLL: Duration = Duration::from_secs(1);
/// Relevé d'un module injoignable.
const OFFLINE_POLL: Duration = Duration::from_secs(30);
/// Échecs consécutifs avant de signaler le module injoignable.
const FAILURES_BEFORE_OFFLINE: u32 = 3;
/// Échecs consécutifs avant de rechercher le module par sa MAC.
const FAILURES_BEFORE_SEARCH: u32 = 2;
/// Intervalle minimal entre deux recherches d'un même module.
const SEARCH_INTERVAL: Duration = Duration::from_secs(300);
/// Adresses interrogées en même temps pendant une recherche.
const SEARCH_CONCURRENCY: usize = 32;
/// Un état inchangé est tout de même réenregistré à cet intervalle (date du
/// dernier relevé à jour).
const REPORT_REFRESH: Duration = Duration::from_secs(60);
/// Taille maximale d'une réponse du module.
const MAX_BODY: usize = 64 * 1024;

const AUTH_UNSUPPORTED: &str = "module protégé par mot de passe : non pris en charge en HTTP (retirez la protection dans l'interface du module, ou utilisez MQTT)";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ShellyHttpConfig {
    /// Adresse IP ou nom du module.
    pub host: Option<String>,
    /// Adresse MAC du module (12 chiffres hexadécimaux) : vérifiée avant
    /// chaque commande et à chaque relevé.
    pub mac: Option<String>,
    /// Numéro du volet sur le module (0 sur un Shelly 2.5).
    pub channel: u8,
    /// Intervalle de relevé de l'état à l'arrêt (s).
    pub poll_interval_seconds: u32,
}

impl Default for ShellyHttpConfig {
    fn default() -> Self {
        Self {
            host: None,
            mac: None,
            channel: 0,
            poll_interval_seconds: 5,
        }
    }
}

impl ShellyHttpConfig {
    pub fn host(&self) -> Option<&str> {
        self.host.as_deref().map(str::trim).filter(|h| !h.is_empty())
    }

    /// Adresse MAC normalisée, si elle est renseignée et valide.
    pub fn mac(&self) -> Option<String> {
        self.mac.as_deref().and_then(normalize_mac)
    }
}

/// `8c:aa:b5:61:7f:a0` → `8CAAB5617FA0` ; `None` si ce n'est pas une MAC.
pub fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw.trim().chars().filter(|c| !matches!(c, ':' | '-' | ' ')).collect();
    (hex.len() == 12 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| hex.to_ascii_uppercase())
}

pub fn validate(cfg: &ShellyHttpConfig) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if let Some(host) = cfg.host.as_deref().filter(|h| !h.trim().is_empty()) {
        if host.trim() != host {
            errors.push(FieldError::new(
                "config.shelly.host",
                "espaces en début ou en fin interdits",
            ));
        } else if !is_valid_hostname(host) {
            errors.push(FieldError::new(
                "config.shelly.host",
                "adresse IP ou nom d'hôte attendu, sans « http:// » ni port",
            ));
        }
    }
    if cfg
        .mac
        .as_deref()
        .is_some_and(|m| !m.trim().is_empty() && normalize_mac(m).is_none())
    {
        errors.push(FieldError::new(
            "config.shelly.mac",
            "adresse MAC attendue (12 chiffres hexadécimaux)",
        ));
    }
    if cfg.channel > 3 {
        errors.push(FieldError::new("config.shelly.channel", "entre 0 et 3"));
    }
    if !(2..=60).contains(&cfg.poll_interval_seconds) {
        errors.push(FieldError::new(
            "config.shelly.poll_interval_seconds",
            "entre 2 et 60 secondes",
        ));
    }
    errors
}

/// Éléments manquants pour commander le volet.
pub fn missing(cfg: &ShellyHttpConfig) -> Vec<String> {
    let mut missing = Vec::new();
    if cfg.host().is_none() {
        missing.push("adresse du module".to_string());
    }
    if cfg.mac().is_none() {
        missing.push("adresse MAC du module".to_string());
    }
    missing
}

/// Chemin de la requête d'une commande, ou raison du refus.
pub fn command_path(
    cfg: &ShellyHttpConfig,
    caps: &ShutterCapabilities,
    cmd: ShutterCommand,
    value: Option<f64>,
) -> Result<String, String> {
    if let Some(first) = missing(cfg).first() {
        return Err(format!("{first} non renseignée pour cet équipement"));
    }
    let supported = match cmd {
        ShutterCommand::Open => caps.open,
        ShutterCommand::Close => caps.close,
        ShutterCommand::Stop => caps.stop,
        ShutterCommand::SetPosition => caps.position,
    };
    if !supported {
        return Err(format!("l'équipement ne déclare pas la capacité « {} »", cmd.label()));
    }
    let ch = cfg.channel;
    Ok(match cmd {
        ShutterCommand::Open => format!("/roller/{ch}?go=open"),
        ShutterCommand::Close => format!("/roller/{ch}?go=close"),
        ShutterCommand::Stop => format!("/roller/{ch}?go=stop"),
        ShutterCommand::SetPosition => {
            let target = value.ok_or("position cible manquante")?;
            if !target.is_finite() || !(0.0..=100.0).contains(&target) {
                return Err("la position doit être comprise entre 0 et 100".into());
            }
            format!("/roller/{ch}?go=to_pos&roller_pos={}", target.round() as i64)
        }
    })
}

/// État d'un volet (`rollers[<n>]` de `/status`, ou réponse à une commande).
pub fn parse_roller(roller: &Value) -> Result<ShutterReport, String> {
    let obj = roller.as_object().ok_or("état du volet absent de la réponse")?;
    let calibrated = obj.get("positioning").and_then(Value::as_bool).unwrap_or(false);
    let position = obj
        .get("current_pos")
        .and_then(Value::as_f64)
        .filter(|p| calibrated && (0.0..=100.0).contains(p));
    let state = match obj.get("state").and_then(Value::as_str) {
        Some("open") => Some(PhysicalState::Opening),
        Some("close") => Some(PhysicalState::Closing),
        Some("stop") => Some(match position {
            Some(p) if p >= 100.0 => PhysicalState::Open,
            Some(p) if p <= 0.0 => PhysicalState::Closed,
            _ => PhysicalState::Stopped,
        }),
        _ => None,
    };
    if state.is_none() && position.is_none() {
        return Err("état du volet illisible dans la réponse du module".into());
    }
    Ok(ShutterReport { state, position })
}

/// MAC et état du volet `channel` d'après `/status`.
pub fn parse_status(status: &Value, channel: u8) -> Result<(Option<String>, ShutterReport), String> {
    let mac = status.get("mac").and_then(Value::as_str).and_then(normalize_mac);
    let roller = status
        .get("rollers")
        .and_then(Value::as_array)
        .and_then(|r| r.get(usize::from(channel)))
        .ok_or_else(|| format!("le module n'a pas de volet n° {channel} (est-il en mode volet ?)"))?;
    Ok((mac, parse_roller(roller)?))
}

/// Le module à `addr` est-il bien celui attendu ?
fn check_mac(expected: Option<&str>, got: Option<&str>, addr: SocketAddr) -> Result<(), String> {
    let expected = expected
        .ok_or("adresse MAC du module non renseignée : interrogez le module depuis la configuration du volet")?;
    match got {
        Some(got) if got == expected => Ok(()),
        Some(got) => Err(format!(
            "l'adresse {} répond avec un autre module (MAC {got}, attendue {expected})",
            addr.ip()
        )),
        None => Err(format!(
            "le module à l'adresse {} n'indique pas son adresse MAC",
            addr.ip()
        )),
    }
}

/// Adresses voisines de `ip` (même /24), sauf elle-même.
fn neighbours(ip: Ipv4Addr) -> impl Iterator<Item = Ipv4Addr> {
    let [a, b, c, d] = ip.octets();
    (1..=254u8)
        .filter(move |&x| x != d)
        .map(move |x| Ipv4Addr::new(a, b, c, x))
}

// ---------------------------------------------------------------------------
// Accès au module
// ---------------------------------------------------------------------------

/// Requêtes HTTP vers les modules. Remplacé par [`SimulatedShelly`] dans les
/// tests automatisés : aucune requête n'atteint un module réel.
pub trait ShellyHttpClient: Send + Sync {
    /// Document JSON lu en `GET http://<addr><path>`.
    fn get<'a>(&'a self, addr: SocketAddr, path: &'a str) -> BoxFuture<'a, Result<Value, String>>;
    /// Adresse MAC (normalisée) du module Shelly à cette adresse, avec des
    /// délais courts : sert à la recherche d'un module déplacé.
    fn identify(&self, addr: SocketAddr) -> BoxFuture<'_, Option<String>>;
}

pub struct HttpShellyClient {
    web: reqwest::Client,
    probe: reqwest::Client,
}

impl HttpShellyClient {
    pub fn new() -> reqwest::Result<Self> {
        let build = |timeout: Duration, connect: Duration| {
            reqwest::Client::builder()
                .timeout(timeout)
                .connect_timeout(connect)
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")))
                .build()
        };
        Ok(Self {
            web: build(Duration::from_secs(5), Duration::from_secs(3))?,
            probe: build(Duration::from_millis(1500), Duration::from_millis(700))?,
        })
    }

    async fn fetch(client: &reqwest::Client, addr: SocketAddr, path: &str) -> Result<Value, String> {
        let mut response = client
            .get(format!("http://{addr}{path}"))
            .send()
            .await
            .map_err(describe_error)?;
        let status = response.status();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(describe_error)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BODY {
                return Err("réponse du module trop volumineuse".into());
            }
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(AUTH_UNSUPPORTED.into());
        }
        if !status.is_success() {
            let text: String = String::from_utf8_lossy(&body)
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(200)
                .collect();
            let text = text.trim();
            return Err(if text.is_empty() {
                format!("le module a refusé la requête (HTTP {})", status.as_u16())
            } else {
                format!("le module a refusé la requête (HTTP {}) : {text}", status.as_u16())
            });
        }
        serde_json::from_slice(&body).map_err(|_| "réponse du module illisible (JSON attendu)".to_string())
    }
}

fn describe_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "le module ne répond pas (délai dépassé)".into()
    } else if e.is_connect() {
        "connexion au module impossible".into()
    } else {
        format!("échec de la requête HTTP : {}", e.without_url())
    }
}

impl ShellyHttpClient for HttpShellyClient {
    fn get<'a>(&'a self, addr: SocketAddr, path: &'a str) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(Self::fetch(&self.web, addr, path))
    }

    fn identify(&self, addr: SocketAddr) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            let info = Self::fetch(&self.probe, addr, "/shelly").await.ok()?;
            info.get("mac").and_then(Value::as_str).and_then(normalize_mac)
        })
    }
}

/// Module Shelly 2.5 simulé, en mode volet (tests) : répond à son adresse,
/// et d'autres modules peuvent occuper d'autres adresses.
pub struct SimulatedShelly {
    pub inner: Mutex<SimulatedState>,
}

pub struct SimulatedState {
    pub addr: SocketAddr,
    pub mac: String,
    /// `open`, `close` (en course) ou `stop`.
    pub state: String,
    pub position: i64,
    pub calibrated: bool,
    /// Position visée par la course en cours.
    pub target: Option<i64>,
    /// Requêtes reçues : `<ip>:<port><chemin>`, quel que soit le module.
    pub requests: Vec<String>,
    /// Autres modules Shelly (MAC) installés à d'autres adresses.
    pub others: HashMap<SocketAddr, String>,
}

impl Default for SimulatedShelly {
    fn default() -> Self {
        Self {
            inner: Mutex::new(SimulatedState {
                addr: SocketAddr::from(([192, 168, 1, 50], HTTP_PORT)),
                mac: "8CAAB5617FA0".into(),
                state: "stop".into(),
                position: 100,
                calibrated: true,
                target: None,
                requests: Vec::new(),
                others: HashMap::new(),
            }),
        }
    }
}

impl SimulatedShelly {
    /// Termine la course en cours.
    pub fn finish_move(&self) {
        let mut s = self.inner.lock().expect("verrou");
        s.position = match (s.target.take(), s.state.as_str()) {
            (Some(t), _) => t,
            (None, "open") => 100,
            (None, "close") => 0,
            (None, _) => s.position,
        };
        s.state = "stop".into();
    }

    /// Requêtes reçues, puis oubliées.
    pub fn take_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.lock().expect("verrou").requests)
    }

    /// Comme le module réel : pendant un positionnement, `current_pos` vaut
    /// déjà la position visée (relevé du 2026-12-06, firmware 1.14.0).
    fn roller(s: &SimulatedState) -> Value {
        let position = match (s.state.as_str(), s.target) {
            ("open" | "close", Some(target)) => target,
            _ => s.position,
        };
        json!({
            "state": s.state, "source": "http", "power": 0.0, "is_valid": true,
            "safety_switch": false, "overtemperature": false, "stop_reason": "normal",
            "last_direction": "open", "current_pos": if s.calibrated { position } else { -1 },
            "calibrating": false, "positioning": s.calibrated,
        })
    }

    fn answer(s: &mut SimulatedState, addr: SocketAddr, path: &str) -> Result<Value, String> {
        s.requests.push(format!("{addr}{path}"));
        let mac = if addr == s.addr {
            s.mac.clone()
        } else if let Some(other) = s.others.get(&addr) {
            // Autre volet : il répond, mais ne bouge jamais.
            return match path {
                "/shelly" => {
                    Ok(json!({"type": "SHSW-25", "mac": other, "auth": false, "num_rollers": 1, "mode": "roller"}))
                }
                "/status" => {
                    Ok(json!({"mac": other, "rollers": [{"state": "stop", "current_pos": 0, "positioning": true}]}))
                }
                _ => Ok(json!({"state": "stop", "current_pos": 0, "positioning": true})),
            };
        } else {
            return Err("connexion au module impossible".into());
        };
        match path {
            "/shelly" => Ok(json!({
                "type": "SHSW-25", "mac": mac, "auth": false, "fw": "20230913-112234/v1.14.0-gcb84623",
                "discoverable": false, "longid": 1, "num_outputs": 2, "num_meters": 2, "num_rollers": 1, "mode": "roller",
            })),
            "/status" => Ok(json!({"mac": mac, "rollers": [Self::roller(s)]})),
            "/settings" => {
                Ok(json!({"name": "Volet simulé", "device": {"hostname": format!("shellyswitch25-{mac}"), "mac": mac}}))
            }
            "/roller/0?go=open" | "/roller/0?go=close" | "/roller/0?go=stop" => {
                s.state = path.rsplit('=').next().unwrap_or("stop").to_string();
                s.target = None;
                Ok(Self::roller(s))
            }
            p if p.starts_with("/roller/0?go=to_pos&roller_pos=") => {
                if !s.calibrated {
                    return Err("le module a refusé la requête (HTTP 400) : Not calibrated".into());
                }
                let target: i64 = p
                    .rsplit('=')
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("position illisible")?;
                s.state = match target.cmp(&s.position) {
                    std::cmp::Ordering::Greater => "open",
                    std::cmp::Ordering::Less => "close",
                    std::cmp::Ordering::Equal => "stop",
                }
                .into();
                s.target = Some(target);
                Ok(Self::roller(s))
            }
            _ => Err("le module a refusé la requête (HTTP 404) : Not Found".into()),
        }
    }
}

impl ShellyHttpClient for SimulatedShelly {
    fn get<'a>(&'a self, addr: SocketAddr, path: &'a str) -> BoxFuture<'a, Result<Value, String>> {
        let answer = Self::answer(&mut self.inner.lock().expect("verrou"), addr, path);
        Box::pin(async move { answer })
    }

    fn identify(&self, addr: SocketAddr) -> BoxFuture<'_, Option<String>> {
        let s = self.inner.lock().expect("verrou");
        let mac = if addr == s.addr {
            Some(s.mac.clone())
        } else {
            s.others.get(&addr).cloned()
        };
        Box::pin(async move { mac })
    }
}

// ---------------------------------------------------------------------------
// Interrogation d'un module (configuration)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct RollerProbe {
    pub channel: u8,
    pub state: Option<PhysicalState>,
    pub position: Option<f64>,
    /// Volet calibré : positionnement en % possible.
    pub calibrated: bool,
}

/// Ce que le module dit de lui-même, en lecture seule.
#[derive(Debug, Clone, Serialize)]
pub struct ShellyProbe {
    /// Adresse IP interrogée.
    pub address: String,
    /// Modèle (`SHSW-25` : Shelly 2.5).
    pub model: Option<String>,
    pub generation: u64,
    pub mac: Option<String>,
    pub auth: bool,
    /// `roller` (volet) ou `relay` (deux relais).
    pub mode: Option<String>,
    /// Nom donné au module dans son interface.
    pub name: Option<String>,
    pub rollers: Vec<RollerProbe>,
    /// Raisons pour lesquelles le tableau de bord ne peut pas piloter ce
    /// module en HTTP (vide : pilotable).
    pub problems: Vec<String>,
}

/// Lit l'identité et l'état d'un module (bouton « Interroger le module »).
pub async fn probe(client: &dyn ShellyHttpClient, addr: SocketAddr) -> Result<ShellyProbe, String> {
    let info = client.get(addr, "/shelly").await?;
    let text = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .map(|s| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>())
            .filter(|s| !s.trim().is_empty())
    };
    let generation = info.get("gen").and_then(Value::as_u64).unwrap_or(1);
    let auth = info.get("auth").and_then(Value::as_bool).unwrap_or(false)
        || info.get("auth_en").and_then(Value::as_bool).unwrap_or(false);
    let mut out = ShellyProbe {
        address: addr.ip().to_string(),
        model: text(&info, "type").or_else(|| text(&info, "model")),
        generation,
        mac: info.get("mac").and_then(Value::as_str).and_then(normalize_mac),
        auth,
        mode: text(&info, "mode"),
        name: text(&info, "name"),
        rollers: Vec::new(),
        problems: Vec::new(),
    };
    if generation >= 2 {
        out.problems.push(format!(
            "module de génération {generation} : le pilotage HTTP couvre la 1re génération (Shelly 2.5) ; utilisez MQTT"
        ));
        return Ok(out);
    }
    if auth {
        out.problems.push(AUTH_UNSUPPORTED.to_string());
        return Ok(out);
    }
    if out.mac.is_none() {
        out.problems.push("le module n'indique pas son adresse MAC".into());
    }
    if out.mode.as_deref().is_some_and(|m| m != "roller") {
        out.problems.push(format!(
            "module en mode « {} » : passez-le en mode volet (Roller Shutter) dans son interface",
            out.mode.as_deref().unwrap_or_default()
        ));
    }
    let status = client.get(addr, "/status").await?;
    for (i, roller) in status
        .get("rollers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .take(4)
    {
        let report = parse_roller(roller).ok();
        out.rollers.push(RollerProbe {
            channel: i as u8,
            state: report.as_ref().and_then(|r| r.state),
            position: report.as_ref().and_then(|r| r.position),
            calibrated: roller.get("positioning").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    if out.rollers.is_empty() && out.problems.is_empty() {
        out.problems.push("aucun volet dans le statut du module".into());
    }
    if out.name.is_none() {
        if let Ok(settings) = client.get(addr, "/settings").await {
            out.name = text(&settings, "name");
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Liaison avec les volets configurés
// ---------------------------------------------------------------------------

/// Suivi d'un volet piloté en HTTP.
#[derive(Debug, Default)]
pub(super) struct Link {
    /// Adresse où le module a été vu (MAC vérifiée).
    addr: Option<SocketAddr>,
    /// Hôte configuré lorsque `addr` a été trouvée : une autre valeur dans la
    /// configuration l'invalide.
    host: Option<String>,
    next_poll: Option<Instant>,
    busy: bool,
    failures: u32,
    error: Option<String>,
    reachable: Option<bool>,
    last_seen: Option<DateTime<Utc>>,
    last_report: Option<(ShutterReport, Instant)>,
    last_search: Option<Instant>,
}

/// Connexion d'un volet piloté en HTTP, pour l'affichage.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionView {
    /// Adresse où le module répond.
    pub address: Option<String>,
    /// `None` tant qu'aucun relevé n'a abouti ni échoué.
    pub reachable: Option<bool>,
    /// Dernière erreur, tant que le module ne répond pas correctement.
    pub error: Option<String>,
    pub last_seen: Option<DateTime<Utc>>,
}

/// Remet `busy` à faux quoi qu'il arrive au relevé.
struct BusyGuard<'a> {
    links: &'a Mutex<HashMap<Uuid, Link>>,
    id: Uuid,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut links) = self.links.lock() {
            if let Some(link) = links.get_mut(&self.id) {
                link.busy = false;
            }
        }
    }
}

impl DeviceService {
    pub fn shelly_connection(&self, device_id: Uuid) -> Option<ConnectionView> {
        let links = self.links.lock().expect("verrou liaisons");
        let link = links.get(&device_id)?;
        Some(ConnectionView {
            address: link.addr.map(|a| a.ip().to_string()),
            reachable: link.reachable,
            error: link.error.clone(),
            last_seen: link.last_seen,
        })
    }

    /// Relève l'état des volets HTTP dont le tour est venu à l'instant `now`.
    pub async fn poll_shelly_http(&self, app: &AppState, now: Instant) {
        let due: Vec<(DeviceRuntime, ShellyHttpConfig)> = {
            let devices = self.devices.read().expect("verrou équipements");
            let mut links = self.links.lock().expect("verrou liaisons");
            links.retain(|id, _| devices.iter().any(|d| d.id == *id && d.shelly_http().is_some()));
            devices
                .iter()
                .filter(|d| d.enabled)
                .filter_map(|d| {
                    let cfg = d.shelly_http()?.clone();
                    if !missing(&cfg).is_empty() {
                        return None;
                    }
                    let link = links.entry(d.id).or_default();
                    if link.busy || link.next_poll.is_some_and(|t| t > now) {
                        return None;
                    }
                    link.busy = true;
                    Some((d.clone(), cfg))
                })
                .collect()
        };
        futures_util::future::join_all(due.into_iter().map(|(d, cfg)| self.poll_one(app, d, cfg, now))).await;
    }

    async fn poll_one(&self, app: &AppState, d: DeviceRuntime, cfg: ShellyHttpConfig, now: Instant) {
        let _guard = BusyGuard {
            links: &self.links,
            id: d.id,
        };
        let mut outcome = self.read_status(app, d.id, &cfg).await;
        let mut relocated = false;
        if outcome.is_err() && self.should_search(d.id, now) {
            if let Some(addr) = self.search(app, &d, &cfg).await {
                relocated = true;
                outcome = self.read_status_at(addr, &cfg).await;
            }
        }
        let pending = self.pending_command(d.id).is_some();
        match outcome {
            Ok((addr, report)) => {
                let (apply, recovered) = {
                    let mut links = self.links.lock().expect("verrou liaisons");
                    let link = links.entry(d.id).or_default();
                    let recovered = link.reachable == Some(false);
                    link.addr = Some(addr);
                    if !relocated {
                        // Après une recherche, l'hôte associé a déjà été mis à jour.
                        link.host = cfg.host().map(str::to_string);
                    }
                    link.failures = 0;
                    link.error = None;
                    link.reachable = Some(true);
                    link.last_seen = Some(Utc::now());
                    let apply = link
                        .last_report
                        .as_ref()
                        .is_none_or(|(r, at)| *r != report || at.elapsed() >= REPORT_REFRESH);
                    if apply {
                        link.last_report = Some((report.clone(), Instant::now()));
                    }
                    let moving = matches!(report.state, Some(PhysicalState::Opening | PhysicalState::Closing));
                    let wait = if moving || pending {
                        FAST_POLL
                    } else {
                        Duration::from_secs(cfg.poll_interval_seconds.into())
                    };
                    link.next_poll = Some(Instant::now() + wait);
                    (apply, recovered)
                };
                if recovered {
                    app.events.emit(
                        NewEvent::new(
                            Category::Device,
                            Severity::Info,
                            "device",
                            format!("« {} » de nouveau joignable ({})", d.name, addr.ip()),
                        )
                        .device(d.id),
                    );
                }
                if apply {
                    self.apply_report(app, &d, &Report::Shutter(report), Utc::now()).await;
                }
            }
            Err(e) => {
                let offline = {
                    let mut links = self.links.lock().expect("verrou liaisons");
                    let link = links.entry(d.id).or_default();
                    link.failures += 1;
                    if e.contains("autre module") {
                        // Adresse occupée par un autre appareil : repartir de l'hôte configuré.
                        link.addr = None;
                    }
                    link.error = Some(e.clone());
                    let offline = link.failures >= FAILURES_BEFORE_OFFLINE && link.reachable != Some(false);
                    if link.failures >= FAILURES_BEFORE_OFFLINE {
                        link.reachable = Some(false);
                    }
                    let wait = if link.failures >= FAILURES_BEFORE_OFFLINE {
                        OFFLINE_POLL
                    } else {
                        Duration::from_secs(cfg.poll_interval_seconds.into())
                    };
                    link.next_poll = Some(Instant::now() + wait);
                    offline
                };
                if offline {
                    tracing::warn!(équipement = %d.name, erreur = %e, "volet Shelly injoignable en HTTP");
                    app.events.emit(
                        NewEvent::new(
                            Category::Device,
                            Severity::Warning,
                            "device",
                            format!("« {} » injoignable : {e}", d.name),
                        )
                        .device(d.id),
                    );
                }
            }
        }
    }

    /// Adresse à utiliser : celle où le module a été vu, sinon l'hôte configuré
    /// (résolu et vérifié contre les réseaux autorisés).
    async fn shelly_addr(&self, app: &AppState, device_id: Uuid, cfg: &ShellyHttpConfig) -> Result<SocketAddr, String> {
        let host = cfg.host().ok_or("adresse du module non renseignée")?;
        let known = self
            .links
            .lock()
            .expect("verrou liaisons")
            .get(&device_id)
            .filter(|l| l.host.as_deref() == Some(host))
            .and_then(|l| l.addr);
        if let Some(addr) = known {
            return Ok(addr);
        }
        let addrs = app.network.resolve_and_check(host, HTTP_PORT).await?;
        addrs
            .iter()
            .find(|a| a.is_ipv4())
            .or(addrs.first())
            .copied()
            .ok_or_else(|| format!("aucune adresse trouvée pour « {host} »"))
    }

    async fn read_status(
        &self,
        app: &AppState,
        device_id: Uuid,
        cfg: &ShellyHttpConfig,
    ) -> Result<(SocketAddr, ShutterReport), String> {
        let addr = self.shelly_addr(app, device_id, cfg).await?;
        self.read_status_at(addr, cfg).await
    }

    async fn read_status_at(
        &self,
        addr: SocketAddr,
        cfg: &ShellyHttpConfig,
    ) -> Result<(SocketAddr, ShutterReport), String> {
        let status = self.shelly.get(addr, "/status").await?;
        let (mac, report) = parse_status(&status, cfg.channel)?;
        check_mac(cfg.mac().as_deref(), mac.as_deref(), addr)?;
        Ok((addr, report))
    }

    fn should_search(&self, device_id: Uuid, now: Instant) -> bool {
        let mut links = self.links.lock().expect("verrou liaisons");
        let link = links.entry(device_id).or_default();
        // L'échec en cours n'est pas encore compté.
        let ready = link.failures + 1 >= FAILURES_BEFORE_SEARCH
            && link
                .last_search
                .is_none_or(|t| now.saturating_duration_since(t) >= SEARCH_INTERVAL);
        if ready {
            link.last_search = Some(now);
        }
        ready
    }

    /// Recherche le module par sa MAC autour de sa dernière adresse connue.
    /// Une adresse IP configurée est remplacée par celle trouvée.
    async fn search(&self, app: &AppState, d: &DeviceRuntime, cfg: &ShellyHttpConfig) -> Option<SocketAddr> {
        let mac = cfg.mac()?;
        let host = cfg.host()?;
        let last = self
            .links
            .lock()
            .expect("verrou liaisons")
            .get(&d.id)
            .and_then(|l| l.addr);
        let base = match last.map(|a| a.ip()).or_else(|| host.parse::<IpAddr>().ok()) {
            Some(IpAddr::V4(ip)) => ip,
            _ => return None,
        };
        let candidates: Vec<SocketAddr> = neighbours(base)
            .filter(|ip| app.network.check_ip(IpAddr::V4(*ip)).is_ok())
            .map(|ip| SocketAddr::from((ip, HTTP_PORT)))
            .collect();
        let client = self.shelly.as_ref();
        let mut probes = stream::iter(candidates)
            .map(|addr| async move { (addr, client.identify(addr).await) })
            .buffer_unordered(SEARCH_CONCURRENCY);
        let mut found = None;
        while let Some((addr, got)) = probes.next().await {
            if got.as_deref() == Some(mac.as_str()) {
                found = Some(addr);
                break;
            }
        }
        drop(probes);
        let found = found?;
        let new_ip = found.ip().to_string();
        let mut stored_host = host.to_string();
        if host.parse::<IpAddr>().is_ok() {
            // Adresse IP configurée : la nouvelle la remplace, si la
            // configuration n'a pas changé entre-temps.
            let updated = sqlx::query(
                "UPDATE devices SET config = jsonb_set(config, '{shelly,host}', to_jsonb($2::text)), updated_at = now()
                 WHERE id = $1 AND config->'shelly'->>'host' = $3",
            )
            .bind(d.id)
            .bind(&new_ip)
            .bind(host)
            .execute(&app.db)
            .await;
            match updated {
                Ok(r) if r.rows_affected() == 1 => {
                    stored_host = new_ip.clone();
                    let mut devices = self.devices.write().expect("verrou équipements");
                    if let Some(cfg) = devices
                        .iter_mut()
                        .find(|x| x.id == d.id)
                        .and_then(|x| x.shelly_http_mut())
                    {
                        cfg.host = Some(new_ip.clone());
                    }
                    app.hub.publish("config_changed", &json!({ "entity": "devices" }));
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "nouvelle adresse du volet non enregistrée");
                }
            }
        }
        {
            let mut links = self.links.lock().expect("verrou liaisons");
            let link = links.entry(d.id).or_default();
            link.addr = Some(found);
            link.host = Some(stored_host);
        }
        app.events.emit(
            NewEvent::new(
                Category::Device,
                Severity::Info,
                "device",
                format!(
                    "« {} » retrouvé à l'adresse {new_ip} (adresse précédente : {base})",
                    d.name
                ),
            )
            .device(d.id),
        );
        Some(found)
    }

    /// Envoie une commande au module après avoir vérifié son identité ;
    /// renvoie l'état rapporté dans la réponse, s'il est lisible.
    pub(super) async fn shelly_command(
        &self,
        app: &AppState,
        device_id: Uuid,
        cfg: &ShellyHttpConfig,
        path: &str,
    ) -> Result<Option<ShutterReport>, String> {
        let addr = self.shelly_addr(app, device_id, cfg).await?;
        let info = self.shelly.get(addr, "/shelly").await?;
        if info.get("auth").and_then(Value::as_bool) == Some(true) {
            return Err(AUTH_UNSUPPORTED.into());
        }
        let mac = info.get("mac").and_then(Value::as_str).and_then(normalize_mac);
        check_mac(cfg.mac().as_deref(), mac.as_deref(), addr)?;
        let response = self.shelly.get(addr, path).await?;
        if let Some(link) = self.links.lock().expect("verrou liaisons").get_mut(&device_id) {
            // Suivre la course de près.
            link.next_poll = Some(Instant::now() + FAST_POLL);
        }
        Ok(parse_roller(&response).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> ShellyHttpConfig {
        ShellyHttpConfig {
            host: Some("192.168.1.22".into()),
            mac: Some("8c:aa:b5:61:7f:a0".into()),
            ..ShellyHttpConfig::default()
        }
    }

    fn all_caps() -> ShutterCapabilities {
        ShutterCapabilities {
            open: true,
            close: true,
            stop: true,
            position: true,
        }
    }

    #[test]
    fn macs_are_normalized() {
        assert_eq!(normalize_mac("8c:aa:b5:61:7f:a0").as_deref(), Some("8CAAB5617FA0"));
        assert_eq!(normalize_mac(" 8CAAB5617FA0 ").as_deref(), Some("8CAAB5617FA0"));
        assert_eq!(normalize_mac("8C-AA-B5-61-7F-A0").as_deref(), Some("8CAAB5617FA0"));
        assert!(normalize_mac("8CAAB5617FA").is_none());
        assert!(normalize_mac("8CAAB5617FAZ").is_none());
    }

    #[test]
    fn config_validation() {
        assert!(validate(&configured()).is_empty());
        assert!(
            validate(&ShellyHttpConfig::default()).is_empty(),
            "configuration vide : incomplète, pas invalide"
        );
        let bad = ShellyHttpConfig {
            host: Some("http://192.168.1.22".into()),
            mac: Some("pas une mac".into()),
            channel: 9,
            poll_interval_seconds: 1,
        };
        let fields: Vec<String> = validate(&bad).into_iter().map(|e| e.field).collect();
        assert_eq!(
            fields,
            [
                "config.shelly.host",
                "config.shelly.mac",
                "config.shelly.channel",
                "config.shelly.poll_interval_seconds"
            ]
        );
        let spaced = ShellyHttpConfig {
            host: Some(" 192.168.1.22".into()),
            ..configured()
        };
        assert_eq!(validate(&spaced).len(), 1);
    }

    #[test]
    fn commands_need_address_mac_and_capability() {
        let err = command_path(&ShellyHttpConfig::default(), &all_caps(), ShutterCommand::Open, None).unwrap_err();
        assert!(err.contains("adresse du module"), "{err}");
        let no_mac = ShellyHttpConfig {
            mac: None,
            ..configured()
        };
        let err = command_path(&no_mac, &all_caps(), ShutterCommand::Open, None).unwrap_err();
        assert!(err.contains("MAC"), "{err}");
        let caps = ShutterCapabilities {
            position: false,
            ..all_caps()
        };
        let err = command_path(&configured(), &caps, ShutterCommand::SetPosition, Some(50.0)).unwrap_err();
        assert!(err.contains("capacité"), "{err}");
    }

    #[test]
    fn builds_command_paths() {
        let cfg = configured();
        let path = |cmd, value| command_path(&cfg, &all_caps(), cmd, value).unwrap();
        assert_eq!(path(ShutterCommand::Open, None), "/roller/0?go=open");
        assert_eq!(path(ShutterCommand::Close, None), "/roller/0?go=close");
        assert_eq!(path(ShutterCommand::Stop, None), "/roller/0?go=stop");
        assert_eq!(
            path(ShutterCommand::SetPosition, Some(42.6)),
            "/roller/0?go=to_pos&roller_pos=43"
        );
        assert!(command_path(&cfg, &all_caps(), ShutterCommand::SetPosition, Some(101.0)).is_err());
        assert!(command_path(&cfg, &all_caps(), ShutterCommand::SetPosition, None).is_err());
        let second = ShellyHttpConfig { channel: 1, ..cfg };
        assert_eq!(
            command_path(&second, &all_caps(), ShutterCommand::Stop, None).unwrap(),
            "/roller/1?go=stop"
        );
    }

    #[test]
    fn reads_roller_states() {
        // Relevé réel d'un Shelly 2.5 (firmware 1.14.0), volet calibré à l'arrêt en haut.
        let status: Value = serde_json::from_str(
            r#"{"wifi_sta":{"connected":true,"ip":"192.168.1.22"},"mqtt":{"connected":false},"mac":"8CAAB5617FA0",
            "rollers":[{"state":"stop","source":"cloud","power":0.00,"is_valid":true,"safety_switch":false,"overtemperature":false,
            "stop_reason":"normal","last_direction":"open","current_pos":100,"calibrating":false,"positioning":true}]}"#,
        )
        .unwrap();
        let (mac, report) = parse_status(&status, 0).unwrap();
        assert_eq!(mac.as_deref(), Some("8CAAB5617FA0"));
        assert_eq!(report.state, Some(PhysicalState::Open));
        assert_eq!(report.position, Some(100.0));
        let err = parse_status(&status, 1).unwrap_err();
        assert!(err.contains("volet n° 1"), "{err}");

        let roller = |state: &str, pos: i64, calibrated: bool| {
            parse_roller(&json!({"state": state, "current_pos": pos, "positioning": calibrated})).unwrap()
        };
        assert_eq!(roller("open", 40, true).state, Some(PhysicalState::Opening));
        assert_eq!(roller("close", 40, true).state, Some(PhysicalState::Closing));
        assert_eq!(roller("stop", 0, true).state, Some(PhysicalState::Closed));
        assert_eq!(roller("stop", 35, true).state, Some(PhysicalState::Stopped));
        let uncalibrated = roller("stop", -1, false);
        assert_eq!(uncalibrated.state, Some(PhysicalState::Stopped));
        assert_eq!(uncalibrated.position, None, "position sans calibrage ignorée");
        assert!(parse_roller(&json!({"state": "weird"})).is_err());
        assert!(parse_roller(&json!("stop")).is_err());
    }

    #[test]
    fn mac_check_protects_against_reassigned_addresses() {
        let addr = SocketAddr::from(([192, 168, 1, 22], 80));
        assert!(check_mac(Some("8CAAB5617FA0"), Some("8CAAB5617FA0"), addr).is_ok());
        let err = check_mac(Some("8CAAB5617FA0"), Some("8CAAB55D6220"), addr).unwrap_err();
        assert!(err.contains("autre module"), "{err}");
        assert!(check_mac(Some("8CAAB5617FA0"), None, addr).is_err());
        assert!(check_mac(None, Some("8CAAB5617FA0"), addr).is_err());
    }

    #[test]
    fn neighbours_cover_the_subnet_except_the_address_itself() {
        let all: Vec<Ipv4Addr> = neighbours(Ipv4Addr::new(192, 168, 1, 22)).collect();
        assert_eq!(all.len(), 253);
        assert!(!all.contains(&Ipv4Addr::new(192, 168, 1, 22)));
        assert!(all.contains(&Ipv4Addr::new(192, 168, 1, 1)));
        assert!(all.contains(&Ipv4Addr::new(192, 168, 1, 254)));
    }

    #[tokio::test]
    async fn probe_describes_the_module() {
        let sim = SimulatedShelly::default();
        let addr = sim.inner.lock().unwrap().addr;
        let p = probe(&sim, addr).await.unwrap();
        assert_eq!(p.model.as_deref(), Some("SHSW-25"));
        assert_eq!(p.mac.as_deref(), Some("8CAAB5617FA0"));
        assert_eq!(p.generation, 1);
        assert_eq!(p.name.as_deref(), Some("Volet simulé"));
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        assert_eq!(p.rollers.len(), 1);
        assert!(p.rollers[0].calibrated);
        assert_eq!(p.rollers[0].state, Some(PhysicalState::Open));
        assert!(probe(&sim, SocketAddr::from(([192, 168, 1, 99], 80))).await.is_err());
    }
}
