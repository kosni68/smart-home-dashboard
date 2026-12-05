//! Scanner d'adresses IP du réseau local.
//!
//! Le backend tourne dans un réseau Docker « bridge » : pas d'ARP (adresses
//! MAC). Un hôte est actif s'il répond au ping (socket ICMP sans privilège,
//! permise dans les conteneurs) ou si l'un des ports sondés accepte la
//! connexion ou la refuse (RST). Un appareil qui ignore le ping et tous ces
//! ports (pare-feu, téléphone en veille) reste invisible. Toutes les adresses
//! sondées doivent appartenir aux réseaux autorisés (`ALLOWED_NETWORKS`),
//! vérifiés par l'appelant.
//!
//! Identification des appareils trouvés :
//! - **nom DNS** : le résolveur de Docker Desktop ne répond pas aux requêtes
//!   inverses sur les adresses locales ; la box (appareil du réseau dont le
//!   port 53 est ouvert, retenu d'un scan à l'autre) est donc interrogée
//!   directement, puis le résolveur du système ;
//! - **page web** : titre et logiciel du serveur ;
//! - **modules Shelly** : nom donné à l'appareil (à défaut, à ses sorties),
//!   modèle, adresse MAC et préfixe MQTT, lus en lecture seule sur `/shelly`
//!   puis `/settings` (1re génération) ou `Shelly.GetConfig` (génération 2
//!   et suivantes), sauf si l'appareil exige des identifiants.

use std::{
    collections::{HashMap, HashSet},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use futures_util::{StreamExt, future::join_all, stream};
use ipnet::{IpNet, Ipv4Net};
use serde::Serialize;
use serde_json::Value;
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;

/// Nombre maximal d'adresses par scan (un /22).
pub const MAX_HOSTS: usize = 1024;
/// Délai des sondes TCP vers une adresse qui n'a pas répondu au ping.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1000);
/// Délai des sondes TCP vers un appareil qui a répondu au ping : sous Docker
/// Desktop, le relais Windows ne transmet un refus qu'après environ 2 s.
const ALIVE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Envois de ping par tour, au plus (adresses restées muettes).
const PING_ROUNDS: usize = 2;
/// Attente des réponses après le dernier envoi d'un tour.
const PING_WAIT: Duration = Duration::from_secs(1);
/// Envois successifs avant une courte pause.
const PING_BATCH: usize = 32;
/// Connexions TCP simultanées, tous hôtes confondus.
const MAX_CONNECTIONS: usize = 256;
const HOST_CONCURRENCY: usize = 64;
/// Hôtes complétés simultanément (nom, page web).
const DETAIL_CONCURRENCY: usize = 16;
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
/// Délai d'une requête DNS inverse adressée à un serveur du réseau local.
const LAN_DNS_TIMEOUT: Duration = Duration::from_millis(1500);
/// Serveurs DNS du réseau local interrogés, au plus.
const MAX_RESOLVERS: usize = 2;
const TITLE_MAX_BYTES: usize = 32 * 1024;
/// Taille maximale d'un document JSON lu sur un appareil (configuration
/// complète d'un module Shelly Pro comprise).
const JSON_MAX_BYTES: usize = 128 * 1024;
/// Longueur maximale d'un nom ou d'un modèle lu sur un appareil.
const LABEL_MAX_CHARS: usize = 80;

/// Ports sondés et service habituel.
pub const PORTS: &[(u16, &str)] = &[
    (21, "FTP"),
    (22, "SSH"),
    (23, "Telnet"),
    (53, "DNS"),
    (80, "HTTP"),
    (139, "NetBIOS"),
    (443, "HTTPS"),
    (445, "SMB"),
    (554, "RTSP"),
    (631, "IPP"),
    (1400, "Sonos"),
    (1883, "MQTT"),
    (3389, "Bureau à distance"),
    (5000, "UPnP / DSM"),
    (5900, "VNC"),
    (6053, "ESPHome"),
    (6668, "Tuya"),
    (7000, "AirPlay"),
    (8008, "Google Cast"),
    (8080, "HTTP"),
    (8123, "Home Assistant"),
    (8443, "HTTPS"),
    (8883, "MQTT TLS"),
    (9100, "Impression"),
    (62078, "Apple iOS"),
];

/// Ports d'où lire le titre de la page web, par ordre de préférence.
const WEB_PORTS: &[(u16, &str)] = &[(80, "http"), (8080, "http"), (443, "https"), (8443, "https")];

/// Adresses désignées par une cible : adresse seule (`192.168.1.20`), réseau
/// CIDR (`192.168.1.0/24`, sans adresses de réseau ni de diffusion) ou
/// intervalle (`192.168.1.10-192.168.1.50` ou `192.168.1.10-50`).
pub fn parse_target(input: &str) -> Result<Vec<Ipv4Addr>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("indiquez une adresse, un réseau ou un intervalle".into());
    }
    if input.contains(':') {
        return Err("seules les adresses IPv4 sont prises en charge".into());
    }
    let too_many = || format!("{MAX_HOSTS} adresses au plus par scan (un /22)");
    if input.contains('/') {
        let net: Ipv4Net = input
            .parse()
            .map_err(|_| format!("réseau invalide : « {input} » (ex. : 192.168.1.0/24)"))?;
        if net.prefix_len() < 22 {
            return Err(too_many());
        }
        return Ok(net.hosts().collect());
    }
    if let Some((first, last)) = input.split_once('-') {
        let start: Ipv4Addr = first
            .trim()
            .parse()
            .map_err(|_| format!("adresse de début invalide : « {} »", first.trim()))?;
        let last = last.trim();
        let end = match last.parse::<Ipv4Addr>() {
            Ok(ip) => ip,
            Err(_) => {
                let octet: u8 = last
                    .parse()
                    .map_err(|_| format!("adresse de fin invalide : « {last} »"))?;
                let [a, b, c, _] = start.octets();
                Ipv4Addr::new(a, b, c, octet)
            }
        };
        let (start, end) = (u32::from(start), u32::from(end));
        if end < start {
            return Err("l'adresse de fin précède l'adresse de début".into());
        }
        if (end - start) as usize >= MAX_HOSTS {
            return Err(too_many());
        }
        return Ok((start..=end).map(Ipv4Addr::from).collect());
    }
    input
        .parse::<Ipv4Addr>()
        .map(|ip| vec![ip])
        .map_err(|_| format!("adresse invalide : « {input} »"))
}

/// Cibles proposées : le /24 des appareils connus (broker MQTT, caméras) puis
/// les réseaux autorisés assez petits pour un scan.
pub fn suggestions(allowed: &[IpNet], known: &[Ipv4Addr]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let nets = known
        .iter()
        .filter_map(|ip| Ipv4Net::new(*ip, 24).ok().map(|n| n.trunc()))
        .filter(|net| allowed.iter().any(|a| a.contains(&IpNet::V4(*net))))
        .chain(allowed.iter().filter_map(|n| match n {
            IpNet::V4(v4) if v4.prefix_len() >= 22 => Some(v4.trunc()),
            _ => None,
        }));
    for net in nets {
        let net = net.to_string();
        if !out.contains(&net) {
            out.push(net);
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenPort {
    pub port: u16,
    pub service: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Host {
    pub ip: Ipv4Addr,
    /// Nom obtenu par résolution DNS inverse (souvent fourni par la box).
    pub hostname: Option<String>,
    /// Temps de réponse au ping, à défaut de la réponse TCP la plus rapide.
    pub latency_ms: f64,
    pub open_ports: Vec<OpenPort>,
    /// Titre de la page web de l'appareil.
    pub http_title: Option<String>,
    /// Logiciel du serveur web (en-tête `Server`).
    pub http_server: Option<String>,
    /// Type d'appareil probable d'après les ports ouverts et la page web.
    pub hint: Option<&'static str>,
    /// Identité annoncée par l'appareil lui-même (modules Shelly).
    #[serde(flatten)]
    pub identity: Identity,
    /// Appareil déjà configuré dans le tableau de bord (renseigné à la lecture).
    pub known: Option<String>,
}

impl Host {
    fn new(ip: Ipv4Addr, latency: Duration, open_ports: Vec<OpenPort>) -> Self {
        let mut host = Self {
            ip,
            hostname: None,
            latency_ms: (latency.as_secs_f64() * 10_000.0).round() / 10.0,
            open_ports: Vec::new(),
            http_title: None,
            http_server: None,
            hint: None,
            identity: Identity::default(),
            known: None,
        };
        host.set_ports(open_ports);
        host
    }

    fn ports(&self) -> Vec<u16> {
        self.open_ports.iter().map(|p| p.port).collect()
    }

    fn set_ports(&mut self, open_ports: Vec<OpenPort>) {
        self.open_ports = open_ports;
        self.hint = device_hint(&self.ports(), "");
    }

    /// Identifiants qui désignent l'appareil dans des topics MQTT : préfixe
    /// de ses topics, puis identifiant de l'appareil.
    pub fn mqtt_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = [&self.identity.mqtt_prefix, &self.identity.device_id]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        ids.dedup();
        ids
    }
}

/// Identité annoncée par l'appareil (modules Shelly).
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Identity {
    /// Nom donné à l'appareil dans sa configuration (« Volet du salon »).
    pub device_name: Option<String>,
    /// Modèle (« Shelly 2.5 (SHSW-25) »).
    pub model: Option<String>,
    /// Adresse MAC (« 8C:AA:B5:5D:62:20 »).
    pub mac: Option<String>,
    /// Identifiant de l'appareil (« shellyswitch25-8CAAB55D6220 »).
    pub device_id: Option<String>,
    /// Préfixe de ses topics, quand MQTT est activé sur l'appareil.
    pub mqtt_prefix: Option<String>,
}

/// Un topic MQTT désigne-t-il l'appareil d'identifiant ou de préfixe `id` ?
/// L'identifiant doit correspondre à un ou plusieurs segments complets du
/// topic, sans tenir compte de la casse.
pub fn topic_mentions(topic: &str, id: &str) -> bool {
    let id = id.trim_matches('/');
    !id.is_empty() && format!("/{}/", topic.to_ascii_lowercase()).contains(&format!("/{}/", id.to_ascii_lowercase()))
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScanState {
    Running,
    Done,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanView {
    pub target: String,
    pub state: ScanState,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub total: usize,
    pub scanned: usize,
    /// Ping utilisable (sinon, détection par ports TCP uniquement).
    pub ping: bool,
    /// Hôtes actifs, triés par adresse.
    pub hosts: Vec<Host>,
}

struct Progress {
    state: ScanState,
    finished_at: Option<DateTime<Utc>>,
    scanned: usize,
    ping: bool,
    hosts: Vec<Host>,
}

pub struct Scan {
    target: String,
    started_at: DateTime<Utc>,
    total: usize,
    cancel: CancellationToken,
    /// Serveurs DNS du réseau local repérés par les scans précédents.
    resolvers: Vec<Ipv4Addr>,
    progress: Mutex<Progress>,
}

impl Scan {
    fn lock(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.progress.lock().expect("verrou scan réseau")
    }

    /// Serveurs DNS du réseau local : appareils trouvés dont le port 53 est
    /// ouvert (la box), puis ceux des scans précédents.
    fn dns_servers(&self) -> Vec<Ipv4Addr> {
        let mut servers: Vec<Ipv4Addr> = self
            .lock()
            .hosts
            .iter()
            .filter(|h| h.open_ports.iter().any(|p| p.port == 53))
            .map(|h| h.ip)
            .collect();
        servers.sort_by_key(|ip| u32::from(*ip));
        for ip in &self.resolvers {
            if !servers.contains(ip) {
                servers.push(*ip);
            }
        }
        servers.truncate(MAX_RESOLVERS);
        servers
    }

    pub fn view(&self) -> ScanView {
        let p = self.lock();
        let mut hosts = p.hosts.clone();
        hosts.sort_by_key(|h| u32::from(h.ip));
        ScanView {
            target: self.target.clone(),
            state: p.state,
            started_at: self.started_at,
            finished_at: p.finished_at,
            total: self.total,
            scanned: p.scanned,
            ping: p.ping,
            hosts,
        }
    }

    fn finish(&self, state: ScanState) {
        let mut p = self.lock();
        if p.finished_at.is_none() {
            p.state = state;
            p.finished_at = Some(Utc::now());
        }
    }
}

/// Scan en cours ou dernier scan terminé (en mémoire uniquement).
#[derive(Default)]
pub struct NetScanService {
    current: Mutex<Option<Arc<Scan>>>,
}

impl NetScanService {
    pub fn current(&self) -> Option<Arc<Scan>> {
        self.current.lock().expect("verrou scan réseau").clone()
    }

    /// Enregistre un nouveau scan, sauf si un autre est en cours. Le scan est
    /// ensuite exécuté par [`run`]. Les serveurs DNS du scan précédent sont
    /// retenus : le scan d'une adresse seule obtient aussi son nom.
    pub fn begin(&self, target: String, total: usize, cancel: CancellationToken) -> Option<Arc<Scan>> {
        let mut current = self.current.lock().expect("verrou scan réseau");
        if current.as_ref().is_some_and(|s| s.lock().state == ScanState::Running) {
            return None;
        }
        let resolvers = current.as_ref().map(|s| s.dns_servers()).unwrap_or_default();
        let scan = Arc::new(Scan {
            target,
            started_at: Utc::now(),
            total,
            cancel,
            resolvers,
            progress: Mutex::new(Progress {
                state: ScanState::Running,
                finished_at: None,
                scanned: 0,
                ping: true,
                hosts: Vec::new(),
            }),
        });
        *current = Some(scan.clone());
        Some(scan)
    }

    /// Interrompt le scan en cours ; `false` s'il n'y en avait aucun.
    pub fn cancel(&self) -> bool {
        match self.current() {
            Some(scan) if scan.lock().state == ScanState::Running => {
                scan.cancel.cancel();
                scan.finish(ScanState::Cancelled);
                true
            }
            _ => false,
        }
    }
}

/// Déroulement, les hôtes actifs étant publiés au fil de l'eau : ping de
/// toutes les adresses, ports TCP des appareils qui ont répondu, puis des
/// autres adresses (appareils qui ignorent le ping), enfin nom et page web.
/// Les phases se suivent : sous Docker Desktop, les connexions en attente vers
/// des adresses inoccupées engorgent le relais réseau et feraient manquer les
/// réponses des appareils actifs.
pub async fn run(scan: Arc<Scan>, addrs: Vec<Ipv4Addr>) {
    let pinged = match ping_sweep(&addrs, &scan.cancel).await {
        Ok(pinged) => pinged,
        Err(e) => {
            tracing::warn!(error = %e, "ping indisponible : détection par ports TCP uniquement");
            scan.lock().ping = false;
            HashMap::new()
        }
    };
    scan.lock()
        .hosts
        .extend(pinged.iter().map(|(&ip, &rtt)| Host::new(ip, rtt, Vec::new())));
    let (alive, silent): (Vec<Ipv4Addr>, Vec<Ipv4Addr>) = addrs.into_iter().partition(|ip| pinged.contains_key(ip));
    let permits = Semaphore::new(MAX_CONNECTIONS);
    probe_phase(&scan, alive, ALIVE_CONNECT_TIMEOUT, &permits).await;
    probe_phase(&scan, silent, CONNECT_TIMEOUT, &permits).await;
    describe_phase(&scan).await;
    scan.finish(if scan.cancel.is_cancelled() {
        ScanState::Cancelled
    } else {
        ScanState::Done
    });
}

/// Ports TCP de chaque adresse : une adresse qui accepte ou refuse une
/// connexion est active.
async fn probe_phase(scan: &Scan, ips: Vec<Ipv4Addr>, timeout: Duration, permits: &Semaphore) {
    let mut probes = pin!(
        stream::iter(ips)
            .map(|ip| async move { (ip, probe_ports(ip, timeout, permits).await) })
            .buffer_unordered(HOST_CONCURRENCY)
            .take_until(scan.cancel.cancelled())
    );
    while let Some((ip, (latency, open_ports))) = probes.next().await {
        let mut p = scan.lock();
        p.scanned += 1;
        if let Some(host) = p.hosts.iter_mut().find(|h| h.ip == ip) {
            host.set_ports(open_ports);
        } else if let Some(latency) = latency {
            p.hosts.push(Host::new(ip, latency, open_ports));
        }
    }
}

/// Nom, page web et identité des appareils trouvés.
async fn describe_phase(scan: &Scan) {
    let found: Vec<(Ipv4Addr, Vec<u16>)> = scan.lock().hosts.iter().map(|h| (h.ip, h.ports())).collect();
    let resolvers = scan.dns_servers();
    let resolvers = resolvers.as_slice();
    let web = web_client();
    let web = web.as_ref();
    let mut details = pin!(
        stream::iter(found)
            .map(|(ip, ports)| async move {
                let (hostname, page, identity) = describe(ip, &ports, web, resolvers).await;
                (ip, ports, hostname, page, identity)
            })
            .buffer_unordered(DETAIL_CONCURRENCY)
            .take_until(scan.cancel.cancelled())
    );
    while let Some((ip, ports, hostname, page, identity)) = details.next().await {
        let mut p = scan.lock();
        if let Some(host) = p.hosts.iter_mut().find(|h| h.ip == ip) {
            host.hint = device_hint(&ports, &page.text());
            host.hostname = hostname;
            host.http_title = page.title;
            host.http_server = page.server;
            host.identity = identity;
        }
    }
}

/// Balayage ICMP : délai de réponse de chaque adresse qui répond au ping.
/// Socket « datagramme » sans privilège, permise dans les conteneurs Docker
/// (`net.ipv4.ping_group_range`) ; erreur si le système la refuse.
async fn ping_sweep(addrs: &[Ipv4Addr], cancel: &CancellationToken) -> io::Result<HashMap<Ipv4Addr, Duration>> {
    let socket = icmp_socket()?;
    let targets: HashSet<Ipv4Addr> = addrs.iter().copied().collect();
    let base = Instant::now();
    let micros = || base.elapsed().as_micros() as u64;
    let mut alive = HashMap::new();
    for _ in 0..PING_ROUNDS {
        let pending: Vec<Ipv4Addr> = addrs.iter().filter(|ip| !alive.contains_key(*ip)).copied().collect();
        if pending.is_empty() || cancel.is_cancelled() {
            break;
        }
        let send = async {
            for (i, ip) in pending.iter().enumerate() {
                // Échec d'envoi (réseau inaccessible…) : adresse simplement absente.
                let _ = socket.send_to(&echo_request(i as u16, micros()), (*ip, 0)).await;
                if i % PING_BATCH == PING_BATCH - 1 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            tokio::time::sleep(PING_WAIT).await;
        };
        let receive = async {
            let mut buf = [0u8; 256];
            while alive.len() < targets.len() {
                let Ok((len, SocketAddr::V4(from))) = socket.recv_from(&mut buf).await else {
                    continue;
                };
                let rtt = echo_reply_rtt(&buf[..len], micros()).filter(|_| targets.contains(from.ip()));
                if let Some(rtt) = rtt {
                    alive.entry(*from.ip()).or_insert(rtt);
                }
            }
        };
        tokio::select! {
            _ = send => {}
            _ = receive => {}
            _ = cancel.cancelled() => {}
        }
    }
    Ok(alive)
}

fn icmp_socket() -> io::Result<UdpSocket> {
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::ICMPV4),
    )?;
    socket.set_nonblocking(true)?;
    // Manipulée comme une socket UDP : envoi et réception de datagrammes.
    UdpSocket::from_std(socket.into())
}

/// Demande d'écho ICMP portant l'instant d'envoi (µs) ; le noyau remplace
/// l'identifiant et recalcule la somme de contrôle.
fn echo_request(seq: u16, sent_us: u64) -> [u8; 16] {
    let mut packet = [0u8; 16];
    packet[0] = 8;
    packet[6..8].copy_from_slice(&seq.to_be_bytes());
    packet[8..16].copy_from_slice(&sent_us.to_be_bytes());
    let sum = icmp_checksum(&packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
    packet
}

fn icmp_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data
        .chunks(2)
        .map(|c| u32::from(u16::from_be_bytes([c[0], c.get(1).copied().unwrap_or(0)])))
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Délai d'une réponse d'écho d'après l'instant d'envoi qu'elle renvoie. L'en-tête
/// IP, présent sur certains systèmes, est ignoré.
fn echo_reply_rtt(packet: &[u8], now_us: u64) -> Option<Duration> {
    let packet = match packet.first() {
        Some(b) if b >> 4 == 4 => packet.get(usize::from(b & 0x0f) * 4..)?,
        _ => packet,
    };
    if packet.len() < 16 || packet[0] != 0 {
        return None;
    }
    let sent = u64::from_be_bytes(packet[8..16].try_into().ok()?);
    Some(Duration::from_micros(now_us.checked_sub(sent)?))
}

enum PortProbe {
    Open(Duration),
    Refused(Duration),
    Silent,
}

async fn probe_port(ip: Ipv4Addr, port: u16, timeout: Duration, permits: &Semaphore) -> PortProbe {
    let Ok(_permit) = permits.acquire().await else {
        return PortProbe::Silent;
    };
    let start = Instant::now();
    match tokio::time::timeout(timeout, TcpStream::connect((ip, port))).await {
        Ok(Ok(_)) => PortProbe::Open(start.elapsed()),
        Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => PortProbe::Refused(start.elapsed()),
        _ => PortProbe::Silent,
    }
}

/// Ports ouverts et délai de la réponse la plus rapide (`None` : aucune).
async fn probe_ports(ip: Ipv4Addr, timeout: Duration, permits: &Semaphore) -> (Option<Duration>, Vec<OpenPort>) {
    let probes = join_all(PORTS.iter().map(|&(port, _)| probe_port(ip, port, timeout, permits))).await;
    let latency = probes
        .iter()
        .filter_map(|p| match p {
            PortProbe::Open(d) | PortProbe::Refused(d) => Some(*d),
            PortProbe::Silent => None,
        })
        .min();
    let open_ports = PORTS
        .iter()
        .zip(&probes)
        .filter(|(_, p)| matches!(p, PortProbe::Open(_)))
        .map(|(&(port, service), _)| OpenPort { port, service })
        .collect();
    (latency, open_ports)
}

/// Nom DNS, page web et identité d'un hôte actif.
async fn describe(
    ip: Ipv4Addr,
    ports: &[u16],
    web: Option<&reqwest::Client>,
    resolvers: &[Ipv4Addr],
) -> (Option<String>, WebInfo, Identity) {
    let (hostname, web) = tokio::join!(reverse_dns(ip, resolvers), async {
        let (web, &(port, scheme)) = web.zip(WEB_PORTS.iter().find(|(port, _)| ports.contains(port)))?;
        let page = web_info(web, ip, port, scheme).await?;
        let identity = match is_shelly(&page.text()) {
            true => shelly_identity(web, &format!("{scheme}://{ip}:{port}"))
                .await
                .unwrap_or_default(),
            false => Identity::default(),
        };
        Some((page, identity))
    });
    let (page, identity) = web.unwrap_or_default();
    (hostname, page, identity)
}

/// Nom DNS d'une adresse : serveurs DNS du réseau local, puis résolveur du
/// système.
async fn reverse_dns(ip: Ipv4Addr, resolvers: &[Ipv4Addr]) -> Option<String> {
    for &server in resolvers {
        if let Some(name) = ptr_lookup(SocketAddr::from((server, 53)), ip).await {
            return Some(name);
        }
    }
    let lookup = tokio::task::spawn_blocking(move || dns_lookup::lookup_addr(&IpAddr::V4(ip)));
    let name = tokio::time::timeout(DNS_TIMEOUT, lookup).await.ok()?.ok()?.ok()?;
    valid_hostname(name.trim_end_matches('.'))
}

fn valid_hostname(name: &str) -> Option<String> {
    (!name.is_empty() && name.len() <= 253 && name.parse::<IpAddr>().is_err()).then(|| name.to_string())
}

/// Requête DNS inverse (PTR) adressée directement à un serveur.
async fn ptr_lookup(server: SocketAddr, ip: Ipv4Addr) -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    socket.connect(server).await.ok()?;
    let [a, b, ..] = *uuid::Uuid::new_v4().as_bytes();
    let id = u16::from_be_bytes([a, b]);
    socket.send(&ptr_query(id, ip)).await.ok()?;
    let mut buf = [0u8; 1500];
    let answer = tokio::time::timeout(LAN_DNS_TIMEOUT, async {
        loop {
            let len = socket.recv(&mut buf).await.ok()?;
            if let Some(answer) = ptr_response(&buf[..len], id) {
                return answer;
            }
        }
    });
    answer.await.ok()?
}

/// Question PTR `d.c.b.a.in-addr.arpa`, récursion demandée.
fn ptr_query(id: u16, ip: Ipv4Addr) -> Vec<u8> {
    let mut packet = Vec::with_capacity(48);
    packet.extend(id.to_be_bytes());
    packet.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    let [a, b, c, d] = ip.octets();
    for label in [d.to_string(), c.to_string(), b.to_string(), a.to_string()]
        .iter()
        .map(String::as_str)
        .chain(["in-addr", "arpa"])
    {
        packet.push(label.len() as u8);
        packet.extend(label.as_bytes());
    }
    packet.extend([0, 0, 12, 0, 1]);
    packet
}

/// Réponse à une question PTR : `None` si le paquet n'est pas la réponse
/// attendue, `Some(None)` si le serveur ne connaît aucun nom.
fn ptr_response(packet: &[u8], id: u16) -> Option<Option<String>> {
    let header = packet.get(..12)?;
    if header[..2] != id.to_be_bytes() || header[2] & 0x80 == 0 {
        return None;
    }
    if header[3] & 0x0f != 0 {
        return Some(None);
    }
    let count = |i: usize| u16::from_be_bytes([header[i], header[i + 1]]);
    let mut pos = 12;
    for _ in 0..count(4) {
        pos = skip_name(packet, pos)? + 4;
    }
    for _ in 0..count(6) {
        pos = skip_name(packet, pos)?;
        let record = packet.get(pos..pos + 10)?;
        let rdata = pos + 10;
        if record[..2] == [0, 12] {
            return Some(read_name(packet, rdata).and_then(|name| valid_hostname(&name)));
        }
        pos = rdata + usize::from(u16::from_be_bytes([record[8], record[9]]));
    }
    Some(None)
}

/// Position qui suit un nom de domaine, éventuellement compressé.
fn skip_name(packet: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        match *packet.get(pos)? {
            0 => return Some(pos + 1),
            len if len & 0xc0 == 0xc0 => return Some(pos + 2),
            len if len & 0xc0 == 0 => pos += 1 + usize::from(len),
            _ => return None,
        }
    }
}

/// Nom de domaine lu à une position, pointeurs de compression suivis ;
/// caractères ASCII visibles uniquement.
fn read_name(packet: &[u8], mut pos: usize) -> Option<String> {
    let mut labels = Vec::new();
    let mut jumps = 0;
    loop {
        let len = *packet.get(pos)?;
        if len == 0 {
            break;
        }
        if len & 0xc0 == 0xc0 {
            jumps += 1;
            if jumps > 16 {
                return None;
            }
            pos = usize::from(u16::from_be_bytes([len & 0x3f, *packet.get(pos + 1)?]));
            continue;
        }
        if len & 0xc0 != 0 {
            return None;
        }
        let label = packet.get(pos + 1..pos + 1 + usize::from(len))?;
        if !label.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        labels.push(String::from_utf8_lossy(label).into_owned());
        pos += 1 + usize::from(len);
    }
    Some(labels.join("."))
}

fn web_client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        // Redirections suivies sur le même appareil uniquement.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let same_host = attempt.previous().first().and_then(|u| u.host_str()) == attempt.url().host_str();
            if same_host && attempt.previous().len() < 3 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        // Certificats auto-signés des appareils du réseau local : seule la
        // page d'accueil est lue, aucun identifiant n'est envoyé.
        .danger_accept_invalid_certs(true)
        .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()
}

#[derive(Debug, Default)]
struct WebInfo {
    title: Option<String>,
    server: Option<String>,
}

impl WebInfo {
    /// Titre et logiciel du serveur, pour reconnaître l'appareil.
    fn text(&self) -> String {
        [self.title.as_deref(), self.server.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Titre de la page d'accueil et logiciel du serveur web. Les pages
/// compressées sont décodées : certains modules (Shelly) les envoient ainsi
/// même sans `Accept-Encoding`.
async fn web_info(web: &reqwest::Client, ip: Ipv4Addr, port: u16, scheme: &str) -> Option<WebInfo> {
    let mut response = web.get(format!("{scheme}://{ip}:{port}/")).send().await.ok()?;
    let server = response
        .headers()
        .get(reqwest::header::SERVER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().chars().take(80).collect::<String>())
        .filter(|s| !s.is_empty());
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() >= TITLE_MAX_BYTES || body.to_ascii_lowercase().windows(8).any(|w| w == b"</title>") {
            break;
        }
    }
    Some(WebInfo {
        title: html_title(&String::from_utf8_lossy(&body)),
        server,
    })
}

/// Titre d'une page HTML, espaces normalisés, 120 caractères au plus.
pub fn html_title(html: &str) -> Option<String> {
    // Décalages identiques : seuls les caractères ASCII changent de casse.
    let lower = html.to_ascii_lowercase();
    let tag = lower.find("<title")?;
    let start = tag + lower[tag..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let text = html[start..end]
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(120).collect())
}

/// Document JSON lu sur un appareil ; `None` si la requête échoue, si
/// l'appareil exige des identifiants ou si le document est trop grand.
async fn get_json(web: &reqwest::Client, url: &str) -> Option<Value> {
    let mut response = web.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > JSON_MAX_BYTES {
            return None;
        }
    }
    serde_json::from_slice(&body).ok()
}

/// Accès aux réglages d'un module Shelly.
#[derive(Debug, PartialEq, Eq)]
enum ShellyApi {
    /// 1re génération : `/settings`.
    Gen1 { auth: bool },
    /// Génération 2 et suivantes : appels RPC.
    Rpc { auth: bool },
}

/// Identité d'un module Shelly, en lecture seule et sans identifiants.
async fn shelly_identity(web: &reqwest::Client, base: &str) -> Option<Identity> {
    let info = get_json(web, &format!("{base}/shelly")).await?;
    let (mut identity, api) = parse_shelly_info(&info)?;
    match api {
        ShellyApi::Gen1 { auth: false } => {
            if let Some(settings) = get_json(web, &format!("{base}/settings")).await {
                apply_gen1_settings(&mut identity, &settings);
            }
        }
        ShellyApi::Rpc { auth: false } => {
            if let Some(config) = get_json(web, &format!("{base}/rpc/Shelly.GetConfig")).await {
                apply_rpc_config(&mut identity, &config);
            }
        }
        _ => {}
    }
    Some(identity)
}

/// Texte lisible d'un champ : caractères de contrôle changés en espaces,
/// espaces normalisés, longueur bornée.
fn label(value: Option<&Value>) -> Option<String> {
    let text: String = value?
        .as_str()?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(LABEL_MAX_CHARS).collect())
}

/// Adresse MAC lisible (`8CAAB55D6220` → `8C:AA:B5:5D:62:20`).
fn format_mac(raw: &str) -> Option<String> {
    let hex: Vec<char> = raw.chars().filter(|c| !matches!(c, ':' | '-')).collect();
    if hex.len() != 12 || !hex.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    Some(
        hex.chunks(2)
            .map(|pair| pair.iter().collect::<String>().to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// Réponse de `/shelly` : modèle, adresse MAC et, depuis la 2e génération,
/// nom et identifiant de l'appareil.
fn parse_shelly_info(info: &Value) -> Option<(Identity, ShellyApi)> {
    let info = info.as_object()?;
    let mac = info.get("mac").and_then(Value::as_str).and_then(format_mac);
    let flag = |key: &str| info.get(key).and_then(Value::as_bool) == Some(true);
    if info.get("gen").and_then(Value::as_u64).is_some_and(|g| g >= 2) {
        let app = label(info.get("app")).map(|app| match app.to_ascii_lowercase().starts_with("shelly") {
            true => app,
            false => format!("Shelly {app}"),
        });
        let model = match (app, label(info.get("model"))) {
            (Some(app), Some(code)) => Some(format!("{app} ({code})")),
            (app, code) => app.or(code),
        };
        let identity = Identity {
            device_name: label(info.get("name")),
            model,
            mac,
            device_id: label(info.get("id")),
            mqtt_prefix: None,
        };
        return Some((identity, ShellyApi::Rpc { auth: flag("auth_en") }));
    }
    let code = label(info.get("type"))?;
    let model = match gen1_model(&code) {
        Some(name) => format!("{name} ({code})"),
        None => code,
    };
    let identity = Identity {
        model: Some(model),
        mac,
        ..Identity::default()
    };
    Some((identity, ShellyApi::Gen1 { auth: flag("auth") }))
}

/// Noms distincts réunis (« Lampe / Prise »), à défaut du nom de l'appareil.
fn join_names(names: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names.into_iter().flatten() {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    let joined = out.join(" / ");
    (!joined.is_empty()).then(|| joined.chars().take(LABEL_MAX_CHARS).collect())
}

/// `/settings` d'un module de 1re génération : nom (sinon ceux de ses relais
/// ou éclairages), identifiant et préfixe MQTT (`shellies/<identifiant MQTT>`).
fn apply_gen1_settings(identity: &mut Identity, settings: &Value) {
    identity.device_name = label(settings.get("name")).or_else(|| {
        let outputs = ["relays", "lights"]
            .into_iter()
            .filter_map(|key| settings.get(key).and_then(Value::as_array))
            .flatten();
        join_names(outputs.map(|o| label(o.get("name"))))
    });
    identity.device_id = label(settings.pointer("/device/hostname"));
    let mqtt = settings.get("mqtt");
    if mqtt.and_then(|m| m.get("enable")).and_then(Value::as_bool) == Some(true) {
        let id = label(mqtt.and_then(|m| m.get("id"))).or_else(|| identity.device_id.clone());
        identity.mqtt_prefix = id.map(|id| format!("shellies/{id}"));
    }
}

/// Composants de sortie dont le nom désigne le module quand l'appareil
/// lui-même n'en a pas (nom souvent donné à la sortie seule : « VR cuisine »).
const NAMED_COMPONENTS: &[&str] = &["cover", "switch", "light", "rgb", "rgbw", "cct"];

/// `Shelly.GetConfig` d'un module de 2e génération ou suivante : nom (sinon
/// ceux de ses sorties) et préfixe des topics MQTT (par défaut, l'identifiant
/// de l'appareil).
fn apply_rpc_config(identity: &mut Identity, config: &Value) {
    if identity.device_name.is_none() {
        identity.device_name = label(config.pointer("/sys/device/name")).or_else(|| {
            let outputs = config.as_object().into_iter().flatten().filter(|(key, _)| {
                key.split_once(':')
                    .is_some_and(|(kind, _)| NAMED_COMPONENTS.contains(&kind))
            });
            join_names(outputs.map(|(_, c)| label(c.get("name"))))
        });
    }
    let mqtt = config.get("mqtt");
    if mqtt.and_then(|m| m.get("enable")).and_then(Value::as_bool) == Some(true) {
        identity.mqtt_prefix = label(mqtt.and_then(|m| m.get("topic_prefix"))).or_else(|| identity.device_id.clone());
    }
}

/// Nom commercial d'un module Shelly de 1re génération.
fn gen1_model(code: &str) -> Option<&'static str> {
    Some(match code {
        "SHSW-1" => "Shelly 1",
        "SHSW-PM" => "Shelly 1PM",
        "SHSW-L" => "Shelly 1L",
        "SHSW-21" => "Shelly 2",
        "SHSW-25" => "Shelly 2.5",
        "SHSW-44" => "Shelly 4Pro",
        "SHPLG-1" | "SHPLG2-1" => "Shelly Plug",
        "SHPLG-S" => "Shelly Plug S",
        "SHPLG-U1" => "Shelly Plug US",
        "SHEM" => "Shelly EM",
        "SHEM-3" => "Shelly 3EM",
        "SHDM-1" => "Shelly Dimmer",
        "SHDM-2" => "Shelly Dimmer 2",
        "SHRGBW2" => "Shelly RGBW2",
        "SHBLB-1" => "Shelly Bulb",
        "SHCB-1" => "Shelly Color Bulb",
        "SHVIN-1" => "Shelly Vintage",
        "SHBDUO-1" => "Shelly Duo",
        "SHHT-1" => "Shelly H&T",
        "SHWT-1" => "Shelly Flood",
        "SHDW-1" | "SHDW-2" => "Shelly Door/Window",
        "SHGS-1" => "Shelly Gas",
        "SHSM-01" => "Shelly Smoke",
        "SHMOS-01" | "SHMOS-02" => "Shelly Motion",
        "SHUNI-1" => "Shelly UNI",
        "SHIX3-1" => "Shelly i3",
        "SHBTN-1" | "SHBTN-2" => "Shelly Button1",
        "SHTRV-01" => "Shelly TRV",
        _ => return None,
    })
}

fn is_shelly(web: &str) -> bool {
    web.to_ascii_lowercase().contains("shelly")
}

/// Type d'appareil probable d'après les ports ouverts et la page web (titre,
/// logiciel du serveur).
pub fn device_hint(ports: &[u16], web: &str) -> Option<&'static str> {
    let has = |port| ports.contains(&port);
    Some(if is_shelly(web) {
        "Module Shelly"
    } else if has(8123) {
        "Home Assistant"
    } else if has(1883) || has(8883) {
        "Broker MQTT"
    } else if has(53) {
        // Avant le RTSP : les box diffusent aussi la télévision.
        "Box ou routeur"
    } else if has(6053) {
        "Module ESPHome"
    } else if has(6668) {
        "Module Tuya"
    } else if has(3389) {
        // Avant le RTSP : un PC peut aussi relayer des flux vidéo.
        "PC Windows"
    } else if has(554) {
        "Caméra ou enregistreur"
    } else if has(62078) {
        "iPhone ou iPad"
    } else if has(9100) || has(631) {
        "Imprimante"
    } else if has(8008) {
        "Appareil Google Cast"
    } else if has(1400) {
        "Enceinte Sonos"
    } else if has(445) && has(5000) {
        "NAS"
    } else if has(7000) {
        "Appareil Apple"
    } else if has(445) || has(139) {
        "Ordinateur ou NAS"
    } else if has(22) {
        "Serveur ou nano-ordinateur"
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_address_network_and_ranges() {
        assert_eq!(
            parse_target(" 192.168.1.20 ").unwrap(),
            vec![Ipv4Addr::new(192, 168, 1, 20)]
        );

        let net = parse_target("192.168.1.0/24").unwrap();
        assert_eq!(net.len(), 254);
        assert_eq!(net[0], Ipv4Addr::new(192, 168, 1, 1));
        assert_eq!(net[253], Ipv4Addr::new(192, 168, 1, 254));
        assert_eq!(parse_target("192.168.1.77/24").unwrap().len(), 254);
        assert_eq!(parse_target("10.0.0.0/22").unwrap().len(), 1022);

        let short = parse_target("192.168.1.10-12").unwrap();
        assert_eq!(short.len(), 3);
        assert_eq!(short[2], Ipv4Addr::new(192, 168, 1, 12));
        let long = parse_target("192.168.1.250 - 192.168.2.5").unwrap();
        assert_eq!(long.len(), 12);
    }

    #[test]
    fn rejects_invalid_or_oversized_targets() {
        for bad in [
            "",
            "routeur",
            "192.168.1.300",
            "192.168.1.0/33",
            "192.168.0.0/16",
            "192.168.1.50-10",
            "192.168.1.10-abc",
            "10.0.0.0-10.0.4.0",
            "fe80::1",
        ] {
            assert!(parse_target(bad).is_err(), "{bad} aurait dû être refusée");
        }
        assert!(parse_target("10.0.0.0-10.0.3.255").is_ok());
    }

    #[test]
    fn suggests_known_subnets_then_small_allowed_networks() {
        let allowed: Vec<IpNet> = ["192.168.0.0/16", "10.0.5.0/24", "172.16.0.0/12"]
            .iter()
            .map(|n| n.parse().unwrap())
            .collect();
        let known = [
            Ipv4Addr::new(192, 168, 1, 171),
            Ipv4Addr::new(192, 168, 1, 196),
            Ipv4Addr::new(8, 8, 8, 8),
        ];
        assert_eq!(suggestions(&allowed, &known), vec!["192.168.1.0/24", "10.0.5.0/24"]);
    }

    #[test]
    fn extracts_html_titles() {
        assert_eq!(
            html_title("<html><head><TITLE lang=\"fr\">\n  Box &amp; Wi-Fi\n</TITLE>").as_deref(),
            Some("Box & Wi-Fi")
        );
        assert_eq!(html_title("<title>Caméra</title>").as_deref(), Some("Caméra"));
        assert_eq!(html_title("<title>   </title>"), None);
        assert_eq!(html_title("<title>sans fin"), None);
        assert_eq!(html_title("pas de html"), None);
        assert_eq!(
            html_title(&format!("<title>{}</title>", "a".repeat(300)))
                .unwrap()
                .len(),
            120
        );
    }

    #[test]
    fn guesses_device_type_from_ports_and_web_page() {
        assert_eq!(device_hint(&[80, 554], ""), Some("Caméra ou enregistreur"));
        assert_eq!(device_hint(&[1883, 8123], ""), Some("Home Assistant"));
        assert_eq!(device_hint(&[80, 445, 5000], ""), Some("NAS"));
        // Freebox : DNS, partage de fichiers et flux RTSP de la télévision.
        assert_eq!(
            device_hint(&[53, 80, 443, 445, 554], "Freebox OS"),
            Some("Box ou routeur")
        );
        assert_eq!(device_hint(&[80], "Shelly Switch Mongoose/6.18"), Some("Module Shelly"));
        assert_eq!(device_hint(&[80], "ShellyHTTP/1.0.0"), Some("Module Shelly"));
        assert_eq!(device_hint(&[80], "GoAhead-http"), None);
        assert_eq!(device_hint(&[80, 6053], ""), Some("Module ESPHome"));
        assert_eq!(device_hint(&[6668], ""), Some("Module Tuya"));
        assert_eq!(device_hint(&[139, 443, 445, 554, 3389], ""), Some("PC Windows"));
    }

    #[test]
    fn builds_echo_requests_and_reads_replies() {
        let request = echo_request(7, 1_000);
        assert_eq!(request[0], 8);
        assert_eq!(icmp_checksum(&request), 0, "somme de contrôle incluse");
        assert_eq!(&request[6..8], &[0, 7]);

        let mut reply = request;
        reply[0] = 0;
        assert_eq!(echo_reply_rtt(&reply, 2_500), Some(Duration::from_micros(1_500)));
        // Avec l'en-tête IPv4 (20 octets) renvoyé par certains systèmes.
        let mut with_ip = vec![0x45u8];
        with_ip.extend([0u8; 19]);
        with_ip.extend(reply);
        assert_eq!(echo_reply_rtt(&with_ip, 2_500), Some(Duration::from_micros(1_500)));

        assert_eq!(echo_reply_rtt(&request, 2_500), None, "demande, pas réponse");
        assert_eq!(echo_reply_rtt(&reply[..10], 2_500), None);
        assert_eq!(echo_reply_rtt(&reply, 500), None, "horodatage futur");
    }

    #[tokio::test]
    async fn ping_sweep_finds_loopback() {
        if let Err(e) = icmp_socket() {
            eprintln!("ping indisponible sur cette machine, test ignoré : {e}");
            return;
        }
        let silent = Ipv4Addr::new(192, 0, 2, 1);
        let alive = ping_sweep(&[Ipv4Addr::LOCALHOST, silent], &CancellationToken::new())
            .await
            .unwrap();
        assert!(alive.contains_key(&Ipv4Addr::LOCALHOST), "{alive:?}");
        assert!(!alive.contains_key(&silent));
    }

    #[tokio::test]
    async fn reads_compressed_page_title_and_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // « <html><head><title>Shelly Switch</title></head><body></body></html> »
        // compressée : envoyée ainsi même sans « Accept-Encoding ».
        const PAGE_GZ: &[u8] = &[
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0xb3, 0xc9, 0x28, 0xc9, 0xcd, 0xb1, 0xb3, 0xc9,
            0x48, 0x4d, 0x4c, 0xb1, 0xb3, 0x29, 0xc9, 0x2c, 0xc9, 0x49, 0xb5, 0x0b, 0xce, 0x48, 0xcd, 0xc9, 0xa9, 0x54,
            0x08, 0x2e, 0xcf, 0x2c, 0x49, 0xce, 0xb0, 0xd1, 0x87, 0x08, 0xda, 0xe8, 0x43, 0x94, 0x24, 0xe5, 0xa7, 0x54,
            0x02, 0x39, 0x50, 0x0a, 0xac, 0x19, 0x00, 0x88, 0x16, 0x47, 0xd2, 0x43, 0x00, 0x00, 0x00,
        ];
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nServer: Mongoose/6.18\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                PAGE_GZ.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(PAGE_GZ).await.unwrap();
        });
        let info = web_info(&web_client().unwrap(), Ipv4Addr::LOCALHOST, port, "http")
            .await
            .unwrap();
        assert_eq!(info.title.as_deref(), Some("Shelly Switch"));
        assert_eq!(info.server.as_deref(), Some("Mongoose/6.18"));
    }

    #[tokio::test]
    async fn local_listener_is_detected_and_scan_completes() {
        let service = NetScanService::default();
        let scan = service.begin("127.0.0.1".into(), 1, CancellationToken::new()).unwrap();
        assert!(service.begin("127.0.0.1".into(), 1, CancellationToken::new()).is_none());
        // Aucun port sondé n'écoute en général : la boucle locale répond
        // tout de même au ping ou par un refus de connexion.
        run(scan.clone(), vec![Ipv4Addr::LOCALHOST]).await;
        let view = scan.view();
        assert_eq!(view.state, ScanState::Done);
        assert_eq!(view.scanned, 1);
        assert_eq!(view.hosts.len(), 1);
        assert_eq!(view.hosts[0].ip, Ipv4Addr::LOCALHOST);
        assert!(service.begin("127.0.0.1".into(), 1, CancellationToken::new()).is_some());
    }

    /// Réponse PTR à une question : nom en clair ou compressé, en octets.
    fn ptr_reply(query: &[u8], rdata: &[u8]) -> Vec<u8> {
        let mut reply = query.to_vec();
        reply[2] = 0x81;
        reply[3] = 0x80;
        reply[7] = 1;
        reply.extend([0xc0, 0x0c, 0, 12, 0, 1, 0, 0, 0, 60]);
        reply.extend((rdata.len() as u16).to_be_bytes());
        reply.extend(rdata);
        reply
    }

    fn encoded(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
        out.push(0);
        out
    }

    #[test]
    fn builds_ptr_queries_and_reads_answers() {
        let ip = Ipv4Addr::new(192, 168, 1, 165);
        let query = ptr_query(0x1234, ip);
        assert_eq!(&query[..2], &[0x12, 0x34]);
        assert_eq!(read_name(&query, 12).as_deref(), Some("165.1.168.192.in-addr.arpa"));
        assert_eq!(&query[query.len() - 4..], &[0, 12, 0, 1], "type PTR, classe IN");

        let reply = ptr_reply(&query, &encoded("shellyswitch25-8caab55d6220.home"));
        assert_eq!(
            ptr_response(&reply, 0x1234),
            Some(Some("shellyswitch25-8caab55d6220.home".to_string()))
        );
        assert_eq!(ptr_response(&reply, 0x4321), None, "autre requête");
        assert_eq!(ptr_response(&query, 0x1234), None, "question, pas réponse");
        assert_eq!(ptr_response(&reply[..20], 0x1234), None, "paquet tronqué");

        // Nom compressé : « box » suivi d'un pointeur vers « arpa » (octet 34).
        let reply = ptr_reply(&query, &[3, b'b', b'o', b'x', 0xc0, 34]);
        assert_eq!(ptr_response(&reply, 0x1234), Some(Some("box.arpa".to_string())));

        // Nom inconnu du serveur (NXDOMAIN) et boucle de pointeurs.
        let mut unknown = query.clone();
        unknown[2] = 0x81;
        unknown[3] = 0x83;
        assert_eq!(ptr_response(&unknown, 0x1234), Some(None));
        // Réponse à l'octet 56 : le pointeur désigne sa propre position.
        let looping = ptr_reply(&query, &[0xc0, 56]);
        assert_eq!(ptr_response(&looping, 0x1234), Some(None));
    }

    #[tokio::test]
    async fn reverse_lookup_asks_the_local_dns_server() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = server.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let (len, from) = server.recv_from(&mut buf).await.unwrap();
            // Paquet étranger d'abord : ignoré par le client.
            server.send_to(&[0u8; 4], from).await.unwrap();
            let reply = ptr_reply(&buf[..len], &encoded("camera-entree.home"));
            server.send_to(&reply, from).await.unwrap();
        });
        let name = ptr_lookup(addr, Ipv4Addr::new(192, 168, 1, 196)).await;
        assert_eq!(name.as_deref(), Some("camera-entree.home"));
    }

    #[test]
    fn dns_servers_are_found_by_port_and_kept_for_the_next_scan() {
        let service = NetScanService::default();
        let first = service
            .begin("192.168.1.0/24".into(), 254, CancellationToken::new())
            .unwrap();
        let dns = |port| OpenPort { port, service: "" };
        first.lock().hosts.extend([
            Host::new(Ipv4Addr::new(192, 168, 1, 254), Duration::ZERO, vec![dns(53), dns(80)]),
            Host::new(Ipv4Addr::new(192, 168, 1, 20), Duration::ZERO, vec![dns(80)]),
        ]);
        first.finish(ScanState::Done);
        let second = service
            .begin("192.168.1.165".into(), 1, CancellationToken::new())
            .unwrap();
        assert_eq!(second.dns_servers(), vec![Ipv4Addr::new(192, 168, 1, 254)]);
        second
            .lock()
            .hosts
            .push(Host::new(Ipv4Addr::new(192, 168, 1, 2), Duration::ZERO, vec![dns(53)]));
        assert_eq!(
            second.dns_servers(),
            vec![Ipv4Addr::new(192, 168, 1, 2), Ipv4Addr::new(192, 168, 1, 254)]
        );
    }

    #[test]
    fn reads_gen1_shelly_identity() {
        let info = serde_json::json!({
            "type": "SHSW-25", "mac": "8CAAB55D6220", "auth": false,
            "fw": "20230913-112234/v1.14.0-gcb84623", "num_outputs": 2, "mode": "roller"
        });
        let (mut identity, api) = parse_shelly_info(&info).unwrap();
        assert_eq!(api, ShellyApi::Gen1 { auth: false });
        assert_eq!(identity.model.as_deref(), Some("Shelly 2.5 (SHSW-25)"));
        assert_eq!(identity.mac.as_deref(), Some("8C:AA:B5:5D:62:20"));

        let mut settings = serde_json::json!({
            "device": { "type": "SHSW-25", "hostname": "shellyswitch25-8CAAB55D6220" },
            "mqtt": { "enable": false, "id": "shellyswitch25-8CAAB55D6220" },
            "name": "  Volet de la\tsalle a manger ",
        });
        apply_gen1_settings(&mut identity, &settings);
        assert_eq!(identity.device_name.as_deref(), Some("Volet de la salle a manger"));
        assert_eq!(identity.device_id.as_deref(), Some("shellyswitch25-8CAAB55D6220"));
        assert_eq!(identity.mqtt_prefix, None, "MQTT désactivé");

        settings["mqtt"] = serde_json::json!({ "enable": true, "id": "volet-salle" });
        settings["name"] = Value::Null;
        apply_gen1_settings(&mut identity, &settings);
        assert_eq!(identity.device_name, None);
        assert_eq!(identity.mqtt_prefix.as_deref(), Some("shellies/volet-salle"));

        // Sans nom d'appareil : noms de ses relais.
        settings["relays"] = serde_json::json!([{ "name": "Lampe" }, { "name": null }, { "name": "Prise" }]);
        apply_gen1_settings(&mut identity, &settings);
        assert_eq!(identity.device_name.as_deref(), Some("Lampe / Prise"));

        let (unknown, api) = parse_shelly_info(&serde_json::json!({ "type": "SHXX-9", "auth": true })).unwrap();
        assert_eq!(api, ShellyApi::Gen1 { auth: true });
        assert_eq!(unknown.model.as_deref(), Some("SHXX-9"));
        assert_eq!(unknown.mac, None);
        assert!(parse_shelly_info(&serde_json::json!({ "mac": "8CAAB55D6220" })).is_none());
    }

    #[test]
    fn reads_rpc_shelly_identity() {
        let info = serde_json::json!({
            "name": "Portail", "id": "shellyplus1-a8032ab12345", "mac": "A8032AB12345",
            "model": "SNSW-001X16EU", "gen": 2, "app": "Plus1", "auth_en": false
        });
        let (mut identity, api) = parse_shelly_info(&info).unwrap();
        assert_eq!(api, ShellyApi::Rpc { auth: false });
        assert_eq!(identity.device_name.as_deref(), Some("Portail"));
        assert_eq!(identity.model.as_deref(), Some("Shelly Plus1 (SNSW-001X16EU)"));
        assert_eq!(identity.mac.as_deref(), Some("A8:03:2A:B1:23:45"));
        assert_eq!(identity.device_id.as_deref(), Some("shellyplus1-a8032ab12345"));

        apply_rpc_config(
            &mut identity,
            &serde_json::json!({ "mqtt": { "enable": true, "topic_prefix": null }, "switch:0": { "name": "Relais" } }),
        );
        assert_eq!(identity.mqtt_prefix.as_deref(), Some("shellyplus1-a8032ab12345"));
        assert_eq!(
            identity.device_name.as_deref(),
            Some("Portail"),
            "nom de l'appareil prioritaire"
        );
        apply_rpc_config(
            &mut identity,
            &serde_json::json!({ "mqtt": { "enable": true, "topic_prefix": "maison/portail" } }),
        );
        assert_eq!(identity.mqtt_prefix.as_deref(), Some("maison/portail"));

        // Volet Gen3 sans nom d'appareil : nom de sa sortie, pas de ses entrées.
        let mut shutter = Identity::default();
        let config = serde_json::json!({
            "sys": { "device": { "name": null } },
            "cover:0": { "name": "VR cuisine" },
            "input:0": { "name": "Bouton" },
            "mqtt": { "enable": false, "topic_prefix": "shellyshutter/cuisine" },
        });
        apply_rpc_config(&mut shutter, &config);
        assert_eq!(shutter.device_name.as_deref(), Some("VR cuisine"));
        assert_eq!(shutter.mqtt_prefix, None, "MQTT désactivé");

        let (gen3, api) =
            parse_shelly_info(&serde_json::json!({ "gen": 3, "app": "ShellyMini1G3", "name": null, "auth_en": true }))
                .unwrap();
        assert_eq!(api, ShellyApi::Rpc { auth: true });
        assert_eq!(gen3.model.as_deref(), Some("ShellyMini1G3"));
        assert_eq!(gen3.device_name, None);
    }

    #[test]
    fn formats_mac_addresses() {
        assert_eq!(format_mac("8caab55d6220").as_deref(), Some("8C:AA:B5:5D:62:20"));
        assert_eq!(format_mac("8C:AA:B5:5D:62:20").as_deref(), Some("8C:AA:B5:5D:62:20"));
        assert_eq!(format_mac("8CAAB55D62"), None);
        assert_eq!(format_mac("8CAAB55D622G"), None);
    }

    #[test]
    fn matches_mqtt_topics_by_whole_segments() {
        assert!(topic_mentions(
            "shellies/shellyswitch25-8CAAB55D6220/roller/0/command",
            "shellyswitch25-8caab55d6220"
        ));
        assert!(topic_mentions("shellies/volet-salle/roller/0", "shellies/volet-salle"));
        assert!(topic_mentions("maison/portail/rpc", "maison/portail/"));
        assert!(topic_mentions("portail", "portail"));
        assert!(!topic_mentions(
            "shellies/shellyplus1-a8032ab123456/rpc",
            "shellyplus1-a8032ab12345"
        ));
        assert!(!topic_mentions("maison/portail-2/rpc", "portail"));
        assert!(!topic_mentions("portail/rpc", ""));

        let mut host = Host::new(Ipv4Addr::LOCALHOST, Duration::ZERO, Vec::new());
        assert!(host.mqtt_ids().is_empty());
        host.identity.device_id = Some("shellyplus1-a8032ab12345".into());
        host.identity.mqtt_prefix = Some("shellyplus1-a8032ab12345".into());
        assert_eq!(host.mqtt_ids(), vec!["shellyplus1-a8032ab12345"]);
    }

    #[tokio::test]
    async fn identifies_a_shelly_module_over_http() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut request = [0u8; 2048];
                let len = socket.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..len]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or_default().to_string();
                let (status, body) = match path.as_str() {
                    "/shelly" => ("200 OK", r#"{"type":"SHSW-25","mac":"8CAAB55D6220","auth":false}"#),
                    "/settings" => (
                        "200 OK",
                        r#"{"device":{"hostname":"shellyswitch25-8CAAB55D6220"},"name":"Volet du salon","mqtt":{"enable":true,"id":"shellyswitch25-8CAAB55D6220"}}"#,
                    ),
                    _ => ("404 Not Found", ""),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
            }
        });
        let identity = shelly_identity(&web_client().unwrap(), &format!("http://127.0.0.1:{port}"))
            .await
            .unwrap();
        assert_eq!(
            identity,
            Identity {
                device_name: Some("Volet du salon".into()),
                model: Some("Shelly 2.5 (SHSW-25)".into()),
                mac: Some("8C:AA:B5:5D:62:20".into()),
                device_id: Some("shellyswitch25-8CAAB55D6220".into()),
                mqtt_prefix: Some("shellies/shellyswitch25-8CAAB55D6220".into()),
            }
        );
    }

    #[test]
    fn cancel_marks_the_scan_immediately() {
        let service = NetScanService::default();
        assert!(!service.cancel());
        let token = CancellationToken::new();
        let scan = service.begin("192.168.1.0/24".into(), 254, token.clone()).unwrap();
        assert!(service.cancel());
        assert!(token.is_cancelled());
        assert_eq!(scan.view().state, ScanState::Cancelled);
        assert!(scan.view().finished_at.is_some());
        assert!(!service.cancel());
    }
}
