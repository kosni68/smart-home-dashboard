//! Scanner d'adresses IP du réseau local.
//!
//! Le backend tourne dans un réseau Docker « bridge » : ni ARP (adresses MAC)
//! ni ping ICMP fiable. Un hôte est donc détecté en TCP : il est actif dès
//! qu'un des ports sondés accepte la connexion ou la refuse (RST). Un appareil
//! qui ignore tous ces ports (pare-feu, téléphone en veille) reste invisible.
//! Toutes les adresses sondées doivent appartenir aux réseaux autorisés
//! (`ALLOWED_NETWORKS`), vérifiés par l'appelant.

use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    pin::pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use futures_util::{StreamExt, future::join_all, stream};
use ipnet::{IpNet, Ipv4Net};
use serde::Serialize;
use tokio::{net::TcpStream, sync::Semaphore};
use tokio_util::sync::CancellationToken;

/// Nombre maximal d'adresses par scan (un /22).
pub const MAX_HOSTS: usize = 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1000);
/// Connexions TCP simultanées, tous hôtes confondus.
const MAX_CONNECTIONS: usize = 256;
const HOST_CONCURRENCY: usize = 64;
/// Hôtes complétés simultanément (nom, page web).
const DETAIL_CONCURRENCY: usize = 16;
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
const TITLE_MAX_BYTES: usize = 32 * 1024;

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
    /// Temps de la réponse TCP la plus rapide.
    pub latency_ms: f64,
    pub open_ports: Vec<OpenPort>,
    /// Titre de la page web de l'appareil.
    pub http_title: Option<String>,
    /// Logiciel du serveur web (en-tête `Server`).
    pub http_server: Option<String>,
    /// Type d'appareil probable d'après les ports ouverts et la page web.
    pub hint: Option<&'static str>,
    /// Appareil déjà configuré dans le tableau de bord (renseigné à la lecture).
    pub known: Option<String>,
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
    /// Hôtes actifs, triés par adresse.
    pub hosts: Vec<Host>,
}

struct Progress {
    state: ScanState,
    finished_at: Option<DateTime<Utc>>,
    scanned: usize,
    hosts: Vec<Host>,
}

pub struct Scan {
    target: String,
    started_at: DateTime<Utc>,
    total: usize,
    cancel: CancellationToken,
    progress: Mutex<Progress>,
}

impl Scan {
    fn lock(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.progress.lock().expect("verrou scan réseau")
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
    /// ensuite exécuté par [`run`].
    pub fn begin(&self, target: String, total: usize, cancel: CancellationToken) -> Option<Arc<Scan>> {
        let mut current = self.current.lock().expect("verrou scan réseau");
        if current.as_ref().is_some_and(|s| s.lock().state == ScanState::Running) {
            return None;
        }
        let scan = Arc::new(Scan {
            target,
            started_at: Utc::now(),
            total,
            cancel,
            progress: Mutex::new(Progress {
                state: ScanState::Running,
                finished_at: None,
                scanned: 0,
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

/// Sonde chaque adresse ; les hôtes actifs sont publiés au fil de l'eau, puis
/// complétés (nom, page web) une fois toutes les sondes terminées : les
/// connexions en attente vers des adresses inoccupées ralentissent sinon les
/// réponses des petits modules.
pub async fn run(scan: Arc<Scan>, addrs: Vec<Ipv4Addr>) {
    let permits = Semaphore::new(MAX_CONNECTIONS);
    let mut probes = pin!(
        stream::iter(addrs)
            .map(|ip| probe_host(ip, &permits))
            .buffer_unordered(HOST_CONCURRENCY)
            .take_until(scan.cancel.cancelled())
    );
    while let Some(host) = probes.next().await {
        let mut p = scan.lock();
        p.scanned += 1;
        p.hosts.extend(host);
    }

    let found: Vec<(Ipv4Addr, Vec<u16>)> = scan
        .lock()
        .hosts
        .iter()
        .map(|h| (h.ip, h.open_ports.iter().map(|p| p.port).collect()))
        .collect();
    let web = web_client();
    let web = web.as_ref();
    let mut details = pin!(
        stream::iter(found)
            .map(|(ip, ports)| async move {
                let (hostname, page) = describe(ip, &ports, web).await;
                (ip, ports, hostname, page)
            })
            .buffer_unordered(DETAIL_CONCURRENCY)
            .take_until(scan.cancel.cancelled())
    );
    while let Some((ip, ports, hostname, page)) = details.next().await {
        let web_text = [page.title.as_deref(), page.server.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let mut p = scan.lock();
        if let Some(host) = p.hosts.iter_mut().find(|h| h.ip == ip) {
            host.hint = device_hint(&ports, &web_text);
            host.hostname = hostname;
            host.http_title = page.title;
            host.http_server = page.server;
        }
    }
    scan.finish(if scan.cancel.is_cancelled() {
        ScanState::Cancelled
    } else {
        ScanState::Done
    });
}

enum PortProbe {
    Open(Duration),
    Refused(Duration),
    Silent,
}

async fn probe_port(ip: Ipv4Addr, port: u16, permits: &Semaphore) -> PortProbe {
    let Ok(_permit) = permits.acquire().await else {
        return PortProbe::Silent;
    };
    let start = Instant::now();
    match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((ip, port))).await {
        Ok(Ok(_)) => PortProbe::Open(start.elapsed()),
        Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => PortProbe::Refused(start.elapsed()),
        _ => PortProbe::Silent,
    }
}

async fn probe_host(ip: Ipv4Addr, permits: &Semaphore) -> Option<Host> {
    let probes = join_all(PORTS.iter().map(|&(port, _)| probe_port(ip, port, permits))).await;
    let latency = probes
        .iter()
        .filter_map(|p| match p {
            PortProbe::Open(d) | PortProbe::Refused(d) => Some(*d),
            PortProbe::Silent => None,
        })
        .min()?;
    let open_ports: Vec<OpenPort> = PORTS
        .iter()
        .zip(&probes)
        .filter(|(_, p)| matches!(p, PortProbe::Open(_)))
        .map(|(&(port, service), _)| OpenPort { port, service })
        .collect();
    let ports: Vec<u16> = open_ports.iter().map(|p| p.port).collect();
    Some(Host {
        ip,
        hostname: None,
        latency_ms: (latency.as_secs_f64() * 10_000.0).round() / 10.0,
        hint: device_hint(&ports, ""),
        open_ports,
        http_title: None,
        http_server: None,
        known: None,
    })
}

/// Nom DNS et page web d'un hôte actif.
async fn describe(ip: Ipv4Addr, ports: &[u16], web: Option<&reqwest::Client>) -> (Option<String>, WebInfo) {
    let (hostname, page) = tokio::join!(reverse_dns(ip), async {
        let (web, &(port, scheme)) = web.zip(WEB_PORTS.iter().find(|(port, _)| ports.contains(port)))?;
        web_info(web, ip, port, scheme).await
    });
    (hostname, page.unwrap_or_default())
}

async fn reverse_dns(ip: Ipv4Addr) -> Option<String> {
    let lookup = tokio::task::spawn_blocking(move || dns_lookup::lookup_addr(&IpAddr::V4(ip)));
    let name = tokio::time::timeout(DNS_TIMEOUT, lookup).await.ok()?.ok()?.ok()?;
    let name = name.trim_end_matches('.');
    (!name.is_empty() && name.parse::<IpAddr>().is_err()).then(|| name.to_string())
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

/// Type d'appareil probable d'après les ports ouverts et la page web (titre,
/// logiciel du serveur).
pub fn device_hint(ports: &[u16], web: &str) -> Option<&'static str> {
    let has = |port| ports.contains(&port);
    Some(if web.to_ascii_lowercase().contains("shelly") {
        "Module Shelly"
    } else if has(8123) {
        "Home Assistant"
    } else if has(1883) || has(8883) {
        "Broker MQTT"
    } else if has(53) {
        // Avant le RTSP : les box diffusent aussi la télévision.
        "Box ou routeur"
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
    } else if has(3389) {
        "PC Windows"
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
        // tout de même par un refus de connexion.
        run(scan.clone(), vec![Ipv4Addr::LOCALHOST]).await;
        let view = scan.view();
        assert_eq!(view.state, ScanState::Done);
        assert_eq!(view.scanned, 1);
        assert_eq!(view.hosts.len(), 1);
        assert_eq!(view.hosts[0].ip, Ipv4Addr::LOCALHOST);
        assert!(service.begin("127.0.0.1".into(), 1, CancellationToken::new()).is_some());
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
