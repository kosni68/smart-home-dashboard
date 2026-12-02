//! Protection contre les accès réseau non souhaités (SSRF).
//!
//! Toute destination saisie par un utilisateur (caméra RTSP, broker MQTT) est
//! résolue puis comparée à une liste blanche de réseaux (`ALLOWED_NETWORKS`).
//! Les adresses de boucle locale, link-local (dont 169.254.169.254),
//! multicast et non spécifiées sont toujours refusées.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use ipnet::IpNet;
use percent_encoding::percent_decode_str;
use url::{Host, Url};

#[derive(Debug, Clone)]
pub struct NetworkPolicy {
    allowed: Vec<IpNet>,
}

impl NetworkPolicy {
    pub fn new(allowed: Vec<IpNet>) -> Self {
        Self { allowed }
    }

    pub fn allowed(&self) -> &[IpNet] {
        &self.allowed
    }

    pub fn check_ip(&self, ip: IpAddr) -> Result<(), String> {
        let ip = reject_dangerous(ip)?;
        if self.allowed.iter().any(|net| net.contains(&ip)) {
            Ok(())
        } else {
            Err(format!(
                "l'adresse {ip} n'appartient à aucun réseau autorisé (variable ALLOWED_NETWORKS)"
            ))
        }
    }

    /// Destination sortante vers un service Internet (notifications push) :
    /// adresse publique, ou réseau autorisé pour un serveur auto-hébergé. Les
    /// autres adresses privées (réseau Docker...) restent refusées.
    pub fn check_outbound_ip(&self, ip: IpAddr) -> Result<(), String> {
        let ip = reject_dangerous(ip)?;
        if self.allowed.iter().any(|net| net.contains(&ip)) || is_public(ip) {
            Ok(())
        } else {
            Err(format!(
                "l'adresse {ip} est privée et n'appartient à aucun réseau autorisé (variable ALLOWED_NETWORKS)"
            ))
        }
    }

    /// Destination sur Internet uniquement (services Web Push) : adresse
    /// publique, quels que soient les réseaux autorisés.
    pub fn check_public_ip(&self, ip: IpAddr) -> Result<(), String> {
        let ip = reject_dangerous(ip)?;
        if is_public(ip) {
            Ok(())
        } else {
            Err(format!("l'adresse {ip} n'est pas une adresse publique"))
        }
    }

    /// Résout un nom d'hôte (ou une IP littérale) et vérifie chaque adresse.
    pub async fn resolve_and_check(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        self.resolve_with(host, port, Self::check_ip).await
    }

    /// Comme [`Self::resolve_and_check`], selon [`Self::check_public_ip`].
    pub async fn resolve_public(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        self.resolve_with(host, port, Self::check_public_ip).await
    }

    /// Comme [`Self::resolve_and_check`], selon [`Self::check_outbound_ip`].
    pub async fn resolve_outbound(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        self.resolve_with(host, port, Self::check_outbound_ip).await
    }

    async fn resolve_with(
        &self,
        host: &str,
        port: u16,
        check: fn(&Self, IpAddr) -> Result<(), String>,
    ) -> Result<Vec<SocketAddr>, String> {
        if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
            check(self, ip)?;
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        if !is_valid_hostname(host) {
            return Err(format!("nom d'hôte invalide : « {host} »"));
        }
        let addrs: Vec<SocketAddr> =
            match tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host, port))).await {
                Ok(Ok(addrs)) => addrs.collect(),
                Ok(Err(e)) => return Err(format!("résolution DNS impossible pour « {host} » : {e}")),
                Err(_) => return Err(format!("délai dépassé lors de la résolution de « {host} »")),
            };
        if addrs.is_empty() {
            return Err(format!("aucune adresse trouvée pour « {host} »"));
        }
        for addr in &addrs {
            check(self, addr.ip())?;
        }
        Ok(addrs)
    }
}

/// Refuse les adresses jamais légitimes (boucle locale, link-local dont
/// 169.254.169.254, multicast, diffusion, non spécifiée) ; normalise les
/// adresses IPv4 encapsulées en IPv6.
fn reject_dangerous(ip: IpAddr) -> Result<IpAddr, String> {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return Err(format!(
            "l'adresse {ip} est interdite (boucle locale, multicast ou non spécifiée)"
        ));
    }
    match ip {
        IpAddr::V4(v4) if v4.is_link_local() || v4.is_broadcast() => {
            Err(format!("l'adresse {ip} est interdite (link-local ou diffusion)"))
        }
        IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 => {
            Err(format!("l'adresse {ip} est interdite (link-local)"))
        }
        _ => Ok(ip),
    }
}

/// Adresse unicast publique (hors plages privées, partagées, réservées et de
/// documentation).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (18..20).contains(&b))
                || a >= 224)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] == 0x0db8)
        }
    }
}

pub fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// URL de flux vidéo analysée, identifiants séparés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamUrl {
    /// URL sans identifiants : c'est la seule forme stockée en clair et
    /// renvoyée aux administrateurs.
    pub sanitized: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub host: String,
    pub port: u16,
}

pub fn parse_stream_url(input: &str) -> Result<StreamUrl, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("l'URL est obligatoire".into());
    }
    if input.len() > 1024 {
        return Err("URL trop longue (1024 caractères maximum)".into());
    }
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("l'URL ne doit contenir ni espace ni caractère de contrôle".into());
    }
    let mut url = Url::parse(input).map_err(|e| format!("URL invalide : {e}"))?;
    let default_port = match url.scheme() {
        "rtsp" => 554,
        "rtsps" => 322,
        "http" => 80,
        "https" => 443,
        other => {
            return Err(format!(
                "schéma « {other} » non pris en charge (rtsp, rtsps, http ou https attendu)"
            ));
        }
    };
    if url.fragment().is_some() {
        return Err("les fragments (#...) ne sont pas autorisés".into());
    }
    let host = match url.host() {
        Some(Host::Domain(d)) => d.to_string(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => return Err("l'URL doit contenir un hôte".into()),
    };
    let port = url.port().unwrap_or(default_port);
    let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
    let username = Some(url.username()).filter(|u| !u.is_empty()).map(decode);
    let password = url.password().filter(|p| !p.is_empty()).map(decode);
    url.set_username("").map_err(|_| "URL invalide".to_string())?;
    url.set_password(None).map_err(|_| "URL invalide".to_string())?;
    Ok(StreamUrl {
        sanitized: url.to_string(),
        username,
        password,
        host,
        port,
    })
}

/// Réinjecte des identifiants dans une URL nettoyée (usage interne
/// uniquement : configuration de la passerelle vidéo).
pub fn with_credentials(sanitized: &str, username: &str, password: Option<&str>) -> Result<String, String> {
    let mut url = Url::parse(sanitized).map_err(|e| format!("URL invalide : {e}"))?;
    url.set_username(username)
        .map_err(|_| "identifiant non applicable à cette URL".to_string())?;
    url.set_password(password)
        .map_err(|_| "mot de passe non applicable à cette URL".to_string())?;
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan_policy() -> NetworkPolicy {
        NetworkPolicy::new(vec!["192.168.1.0/24".parse().unwrap()])
    }

    #[test]
    fn allows_addresses_in_allowed_network() {
        assert!(lan_policy().check_ip("192.168.1.196".parse().unwrap()).is_ok());
    }

    #[test]
    fn rejects_addresses_outside_allowed_networks() {
        assert!(lan_policy().check_ip("8.8.8.8".parse().unwrap()).is_err());
        assert!(lan_policy().check_ip("192.168.2.10".parse().unwrap()).is_err());
    }

    #[test]
    fn always_rejects_dangerous_addresses() {
        let open = NetworkPolicy::new(vec!["0.0.0.0/0".parse().unwrap(), "::/0".parse().unwrap()]);
        for ip in [
            "127.0.0.1",
            "0.0.0.0",
            "169.254.169.254",
            "224.0.0.1",
            "::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                open.check_ip(ip.parse().unwrap()).is_err(),
                "{ip} aurait dû être refusée"
            );
        }
    }

    #[test]
    fn outbound_destinations_are_public_or_allowed() {
        let p = lan_policy();
        for ok in ["8.8.8.8", "159.69.10.1", "192.168.1.50", "2a01:4f8::1"] {
            assert!(p.check_outbound_ip(ok.parse().unwrap()).is_ok(), "{ok}");
        }
        for ko in [
            "172.18.0.3",
            "10.0.0.2",
            "192.168.2.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "fd00::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(p.check_outbound_ip(ko.parse().unwrap()).is_err(), "{ko}");
        }
    }

    #[tokio::test]
    async fn literal_ip_is_checked_without_dns() {
        let addrs = lan_policy().resolve_and_check("192.168.1.171", 1883).await.unwrap();
        assert_eq!(addrs[0].port(), 1883);
        assert!(lan_policy().resolve_and_check("127.0.0.1", 1883).await.is_err());
    }

    #[tokio::test]
    async fn invalid_hostname_is_rejected() {
        assert!(lan_policy().resolve_and_check("bad host!", 80).await.is_err());
    }

    #[test]
    fn parses_stream_url_and_strips_credentials() {
        let parsed = parse_stream_url("rtsp://admin:p%40ss@192.168.1.196:554/stream1").unwrap();
        assert_eq!(parsed.sanitized, "rtsp://192.168.1.196:554/stream1");
        assert_eq!(parsed.username.as_deref(), Some("admin"));
        assert_eq!(parsed.password.as_deref(), Some("p@ss"));
        assert_eq!(parsed.port, 554);
        assert_eq!(parsed.host, "192.168.1.196");
    }

    #[test]
    fn default_port_and_no_credentials() {
        let parsed = parse_stream_url("rtsp://192.168.1.196/stream1").unwrap();
        assert_eq!(parsed.port, 554);
        assert!(parsed.username.is_none());
        assert!(parsed.password.is_none());
    }

    #[test]
    fn accepts_http_streams_with_default_ports() {
        let parsed = parse_stream_url("http://user:pw@192.168.1.84:81/stream?t=1").unwrap();
        assert_eq!(parsed.sanitized, "http://192.168.1.84:81/stream?t=1");
        assert_eq!(parsed.port, 81);
        assert_eq!(parsed.username.as_deref(), Some("user"));
        assert_eq!(parse_stream_url("http://192.168.1.84/mjpg").unwrap().port, 80);
        assert_eq!(parse_stream_url("https://192.168.1.84/mjpg").unwrap().port, 443);
    }

    #[test]
    fn rejects_unsupported_schemes_and_garbage() {
        assert!(parse_stream_url("ftp://192.168.1.10/stream").is_err());
        assert!(parse_stream_url("file:///etc/passwd").is_err());
        assert!(parse_stream_url("rtsp://192.168.1.10/a b").is_err());
        assert!(parse_stream_url("").is_err());
    }

    #[test]
    fn credentials_can_be_reinjected() {
        let url = with_credentials("rtsp://192.168.1.196:554/stream1", "admin", Some("p@ss")).unwrap();
        assert_eq!(url, "rtsp://admin:p%40ss@192.168.1.196:554/stream1");
    }
}
