//! Client ONVIF minimal : événements de la caméra (abonnement « pull-point »)
//! et photo instantanée.
//!
//! Seules quelques opérations sont utilisées ; les réponses SOAP sont lues
//! par un analyseur tolérant (préfixes d'espaces de noms ignorés). Les
//! adresses renvoyées par la caméra (services, abonnement, photo) sont
//! ramenées sur l'hôte configuré : une caméra ne peut pas diriger le serveur
//! vers une autre machine.
//!
//! Authentification : jeton WS-Security (condensé SHA-1, horodaté selon
//! l'horloge de la caméra) pour SOAP, Digest ou Basic pour la photo. Une
//! caméra qui refuse le jeton alors qu'elle n'exige rien est réinterrogée
//! sans authentification.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use chrono::{DateTime, NaiveDate, Utc};
use md5::Md5;
use reqwest::{
    StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE},
};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use url::Url;

use crate::crypto::{base64, random_bytes, to_hex};

pub const DEFAULT_PORT: u16 = 80;
/// Attente maximale d'une interrogation des événements (secondes).
pub const PULL_TIMEOUT_SECONDS: u64 = 10;
/// Durée de vie demandée pour l'abonnement, prolongée régulièrement.
const SUBSCRIPTION_SECONDS: u64 = 120;
const SOAP_TIMEOUT: Duration = Duration::from_secs(8);
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RESPONSE: usize = 512 * 1024;
pub const MAX_SNAPSHOT: usize = 5 * 1024 * 1024;

const NS_SOAP: &str = "http://www.w3.org/2003/05/soap-envelope";
const NS_WSA: &str = "http://www.w3.org/2005/08/addressing";
const NS_DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
const NS_MEDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
const NS_EVENTS: &str = "http://www.onvif.org/ver10/events/wsdl";
const NS_WSN: &str = "http://docs.oasis-open.org/wsn/b-2";
const NS_WSSE: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd";
const NS_WSU: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd";
const PASSWORD_DIGEST: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest";
const BASE64_BINARY: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary";

/// Activité signalée par la caméra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Detection {
    Motion,
    Person,
}

impl Detection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Motion => "mouvement",
            Self::Person => "personne",
        }
    }
}

/// Changement d'état reçu de la caméra.
#[derive(Debug, Clone, PartialEq)]
pub struct OnvifEvent {
    pub detection: Detection,
    pub active: bool,
    /// État initial communiqué à l'abonnement (pas un nouvel événement).
    pub initial: bool,
}

// ---------------------------------------------------------------------------
// Lecture XML tolérante
// ---------------------------------------------------------------------------

/// Élément XML repéré par son nom local.
#[derive(Debug, Clone, Copy)]
pub struct Element<'a> {
    pub attrs: &'a str,
    pub inner: &'a str,
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Position du `>` fermant la balise ouverte en `start` (hors valeurs d'attributs).
fn tag_end(xml: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in xml[start..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(start + i),
            _ => {}
        }
    }
    None
}

/// Prochaine balise ouvrante exactement nommée `name` à partir de `from`.
fn find_open(xml: &str, from: usize, name: &str) -> Option<usize> {
    let pattern = format!("<{name}");
    let mut cursor = from;
    while let Some(rel) = xml[cursor..].find(&pattern) {
        let at = cursor + rel;
        let next = xml[at + pattern.len()..].chars().next();
        if matches!(next, Some(c) if c.is_whitespace() || c == '>' || c == '/') {
            return Some(at);
        }
        cursor = at + pattern.len();
    }
    None
}

/// Éléments `<p:nom …>…</p:nom>` ou `<p:nom …/>` trouvés dans `xml`, quel que
/// soit leur préfixe ; un élément imbriqué dans un élément de même nom fait
/// partie du contenu de ce dernier.
pub fn elements<'a>(xml: &'a str, local: &str) -> Vec<Element<'a>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find('<') {
        let start = pos + rel;
        let rest = &xml[start + 1..];
        let name_len = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        let Some(end) = tag_end(xml, start) else { break };
        if name.is_empty() || name.starts_with(['?', '!']) || local_name(name) != local {
            pos = end + 1;
            continue;
        }
        let self_closing = xml[..end].ends_with('/');
        let attrs = &xml[start + 1 + name_len..if self_closing { end - 1 } else { end }];
        if self_closing {
            out.push(Element { attrs, inner: "" });
            pos = end + 1;
            continue;
        }
        let close = format!("</{name}>");
        let mut depth = 1;
        let mut cursor = end + 1;
        let close_at = loop {
            let Some(next_close) = xml[cursor..].find(&close).map(|i| cursor + i) else {
                return out;
            };
            match find_open(xml, cursor, name).filter(|&o| o < next_close) {
                Some(open) => {
                    let open_end = tag_end(xml, open).unwrap_or(next_close);
                    if !xml[..open_end].ends_with('/') {
                        depth += 1;
                    }
                    cursor = open_end + 1;
                }
                None => {
                    depth -= 1;
                    if depth == 0 {
                        break next_close;
                    }
                    cursor = next_close + close.len();
                }
            }
        };
        out.push(Element {
            attrs,
            inner: &xml[end + 1..close_at],
        });
        pos = close_at + close.len();
    }
    out
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Texte du premier élément `local`.
pub fn text(xml: &str, local: &str) -> Option<String> {
    elements(xml, local)
        .first()
        .map(|e| decode_entities(e.inner.trim()))
        .filter(|t| !t.is_empty())
}

/// Valeur d'un attribut (préfixe ignoré).
pub fn attr(attrs: &str, local: &str) -> Option<String> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = after[1..].find(quote)?;
        let value = &after[1..1 + close];
        if local_name(key) == local {
            return Some(decode_entities(value));
        }
        rest = &after[close + 2..];
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

const PERSON_KEYWORDS: [&str; 3] = ["human", "people", "person"];

/// Type d'activité d'après le sujet ONVIF (`tns1:RuleEngine/CellMotionDetector/Motion`,
/// `tns1:VideoSource/MotionAlarm`, `tns1:UserAlarm/IVA/HumanShapeDetect`…).
pub fn detection_for(topic: &str) -> Option<Detection> {
    let t = topic.to_ascii_lowercase();
    if PERSON_KEYWORDS.iter().any(|k| t.contains(k)) {
        Some(Detection::Person)
    } else if t.contains("motion") {
        Some(Detection::Motion)
    } else {
        None
    }
}

/// Événements reconnus d'une réponse `PullMessages`.
pub fn parse_events(xml: &str) -> Vec<OnvifEvent> {
    elements(xml, "NotificationMessage")
        .into_iter()
        .filter_map(|m| {
            let detection = detection_for(&text(m.inner, "Topic")?)?;
            let initial = ["PropertyOperation=\"Initialized\"", "PropertyOperation='Initialized'"]
                .iter()
                .any(|p| m.inner.contains(p));
            let data = elements(m.inner, "Data");
            let active = elements(data.first()?.inner, "SimpleItem")
                .iter()
                .find_map(|item| parse_bool(&attr(item.attrs, "Value")?))?;
            Some(OnvifEvent {
                detection,
                active,
                initial,
            })
        })
        .collect()
}

/// Activités annoncées par `GetEventProperties`.
pub fn supported_detections(xml: &str) -> Vec<Detection> {
    let topics = elements(xml, "TopicSet")
        .first()
        .map(|e| e.inner.to_ascii_lowercase())
        .unwrap_or_default();
    let mut out = Vec::new();
    if topics.contains("motion") {
        out.push(Detection::Motion);
    }
    if PERSON_KEYWORDS.iter().any(|k| topics.contains(k)) {
        out.push(Detection::Person);
    }
    out
}

/// Heure UTC de la caméra (`GetSystemDateAndTime`).
pub fn parse_camera_time(xml: &str) -> Option<DateTime<Utc>> {
    let utc = elements(xml, "UTCDateTime").first()?.inner;
    let n = |name: &str| text(utc, name)?.parse::<u32>().ok();
    NaiveDate::from_ymd_opt(n("Year")? as i32, n("Month")?, n("Day")?)?
        .and_hms_opt(n("Hour")?, n("Minute")?, n("Second")?)
        .map(|t| t.and_utc())
}

/// Adresse d'un service dans la réponse `GetCapabilities` (`Events`, `Media`).
pub fn capability_xaddr(xml: &str, service: &str) -> Option<String> {
    text(elements(xml, service).first()?.inner, "XAddr")
}

// ---------------------------------------------------------------------------
// Authentification
// ---------------------------------------------------------------------------

/// Condensé WS-Security : Base64(SHA-1(nonce + date + mot de passe)).
pub fn password_digest(nonce: &[u8], created: &str, password: &str) -> String {
    let mut h = Sha1::new();
    h.update(nonce);
    h.update(created.as_bytes());
    h.update(password.as_bytes());
    base64(&h.finalize())
}

fn md5_hex(input: &str) -> String {
    to_hex(&Md5::digest(input.as_bytes()))
}

/// Paramètres `clé=valeur` d'un défi `WWW-Authenticate` (virgules hors guillemets).
fn auth_params(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut parts = Vec::new();
    let (mut current, mut quoted) = (String::new(), false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                current.push(c);
            }
            ',' if !quoted => parts.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    parts.push(current);
    for part in parts {
        if let Some((k, v)) = part.split_once('=') {
            out.insert(k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_string());
        }
    }
    out
}

fn quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// En-tête `Authorization` répondant à un défi Digest MD5 (RFC 7616).
pub fn digest_authorization(
    challenge: &str,
    user: &str,
    password: &str,
    method: &str,
    uri: &str,
    cnonce: &str,
) -> Option<String> {
    let rest = challenge.trim();
    if !rest.get(..6)?.eq_ignore_ascii_case("digest") {
        return None;
    }
    let p = auth_params(&rest[6..]);
    if p.get("algorithm").is_some_and(|a| !a.eq_ignore_ascii_case("md5")) {
        return None;
    }
    let (realm, nonce) = (p.get("realm")?, p.get("nonce")?);
    let qop_auth = p
        .get("qop")
        .is_some_and(|q| q.split(',').any(|x| x.trim().eq_ignore_ascii_case("auth")));
    let ha1 = md5_hex(&format!("{user}:{realm}:{password}"));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    let mut header = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", algorithm=MD5",
        quote(user),
        quote(realm),
        quote(nonce),
        quote(uri)
    );
    let response = if qop_auth {
        header.push_str(&format!(", qop=auth, nc=00000001, cnonce=\"{cnonce}\""));
        md5_hex(&format!("{ha1}:{nonce}:00000001:{cnonce}:auth:{ha2}"))
    } else {
        md5_hex(&format!("{ha1}:{nonce}:{ha2}"))
    };
    header.push_str(&format!(", response=\"{response}\""));
    if let Some(opaque) = p.get("opaque") {
        header.push_str(&format!(", opaque=\"{}\"", quote(opaque)));
    }
    Some(header)
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Abonnement aux événements : adresse appelée et adresse annoncée par la
/// caméra (reprise dans l'en-tête WS-Addressing `To`).
#[derive(Debug, Clone)]
pub struct Subscription {
    url: Url,
    address: String,
}

struct SoapError {
    message: String,
    /// La caméra a répondu (faute SOAP ou statut HTTP d'erreur).
    refused: bool,
}

fn http_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "la caméra ne répond pas (délai dépassé)".into()
    } else if e.is_connect() {
        "connexion impossible au service ONVIF".into()
    } else {
        format!("échange ONVIF interrompu : {}", e.without_url())
    }
}

async fn read_limited(mut resp: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|l| l > max as u64) {
        return Err("réponse de la caméra trop volumineuse".into());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(http_error)? {
        if buf.len() + chunk.len() > max {
            return Err("réponse de la caméra trop volumineuse".into());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub struct OnvifClient {
    http: reqwest::Client,
    base: Url,
    device: Url,
    events: Url,
    media: Url,
    creds: Option<(String, String)>,
    clock_offset: chrono::Duration,
    /// Jeton WS-Security envoyé (désactivé si la caméra le refuse sans l'exiger).
    secure: AtomicBool,
}

impl OnvifClient {
    /// Se connecte au service ONVIF : horloge de la caméra puis adresses des
    /// services. `pinned` : adresse déjà vérifiée par la politique réseau.
    pub async fn connect(
        host: &str,
        port: u16,
        pinned: SocketAddr,
        creds: Option<(String, Option<String>)>,
    ) -> Result<Self, String> {
        let authority = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let base = Url::parse(&format!("http://{authority}/")).map_err(|_| "adresse de caméra invalide".to_string())?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("smart-home-dashboard/", env!("CARGO_PKG_VERSION")))
            .resolve(host, pinned)
            .build()
            .map_err(|e| format!("client HTTP : {e}"))?;
        let device = base.join("onvif/device_service").map_err(|e| e.to_string())?;
        let mut client = Self {
            http,
            events: device.clone(),
            media: device.clone(),
            device,
            base,
            secure: AtomicBool::new(creds.is_some()),
            creds: creds.map(|(u, p)| (u, p.unwrap_or_default())),
            clock_offset: chrono::Duration::zero(),
        };
        let time = client
            .post(
                &client.device,
                &format!("{NS_DEVICE}/GetSystemDateAndTime"),
                None,
                &format!(r#"<GetSystemDateAndTime xmlns="{NS_DEVICE}"/>"#),
                SOAP_TIMEOUT,
                false,
            )
            .await
            .map_err(|e| format!("pas de service ONVIF sur le port {port} : {}", e.message))?;
        if let Some(camera_now) = parse_camera_time(&time) {
            client.clock_offset = camera_now - Utc::now();
        }
        let caps = client
            .call(
                &client.device,
                &format!("{NS_DEVICE}/GetCapabilities"),
                None,
                &format!(r#"<GetCapabilities xmlns="{NS_DEVICE}"><Category>All</Category></GetCapabilities>"#),
                SOAP_TIMEOUT,
            )
            .await?;
        if let Some(url) = capability_xaddr(&caps, "Events").and_then(|x| client.rebase(&x, false)) {
            client.events = url;
        }
        if let Some(url) = capability_xaddr(&caps, "Media").and_then(|x| client.rebase(&x, false)) {
            client.media = url;
        }
        Ok(client)
    }

    /// Conserve chemin et paramètres d'une adresse fournie par la caméra, sur
    /// l'hôte configuré (et le port ONVIF, sauf `keep_port`).
    fn rebase(&self, raw: &str, keep_port: bool) -> Option<Url> {
        let given = Url::parse(raw.trim()).ok()?;
        if !matches!(given.scheme(), "http" | "https") {
            return None;
        }
        let mut url = self.base.clone();
        if keep_port {
            url.set_scheme(given.scheme()).ok()?;
            url.set_port(given.port_or_known_default()).ok()?;
        }
        url.set_path(given.path());
        url.set_query(given.query());
        Some(url)
    }

    fn security_header(&self) -> String {
        let Some((user, password)) = &self.creds else {
            return String::new();
        };
        let nonce: [u8; 16] = random_bytes();
        let created = (Utc::now() + self.clock_offset)
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        format!(
            r#"<Security s:mustUnderstand="1" xmlns="{NS_WSSE}"><UsernameToken><Username>{}</Username><Password Type="{PASSWORD_DIGEST}">{}</Password><Nonce EncodingType="{BASE64_BINARY}">{}</Nonce><Created xmlns="{NS_WSU}">{created}</Created></UsernameToken></Security>"#,
            escape(user),
            password_digest(&nonce, &created, password),
            base64(&nonce),
        )
    }

    async fn post(
        &self,
        url: &Url,
        action: &str,
        to: Option<&str>,
        body: &str,
        timeout: Duration,
        secure: bool,
    ) -> Result<String, SoapError> {
        let mut header = if secure { self.security_header() } else { String::new() };
        header.push_str(&format!("<a:Action>{action}</a:Action>"));
        if let Some(to) = to {
            header.push_str(&format!("<a:To>{}</a:To>", escape(to)));
        }
        let envelope = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="{NS_SOAP}" xmlns:a="{NS_WSA}"><s:Header>{header}</s:Header><s:Body>{body}</s:Body></s:Envelope>"#
        );
        let resp = self
            .http
            .post(url.clone())
            .header(
                CONTENT_TYPE,
                format!("application/soap+xml; charset=utf-8; action=\"{action}\""),
            )
            .timeout(timeout)
            .body(envelope)
            .send()
            .await
            .map_err(|e| SoapError {
                message: http_error(e),
                refused: false,
            })?;
        let status = resp.status();
        let bytes = read_limited(resp, MAX_RESPONSE).await.map_err(|message| SoapError {
            message,
            refused: false,
        })?;
        let xml = String::from_utf8_lossy(&bytes).into_owned();
        if status.is_success() && elements(&xml, "Fault").is_empty() {
            return Ok(xml);
        }
        let reason = text(&xml, "Text")
            .or_else(|| text(&xml, "faultstring"))
            .map(|r| format!(" : {}", r.chars().take(160).collect::<String>()))
            .unwrap_or_default();
        let message = if status == StatusCode::UNAUTHORIZED || reason.to_ascii_lowercase().contains("not authorized") {
            format!("authentification ONVIF refusée : vérifiez les identifiants de la caméra{reason}")
        } else {
            format!("la caméra a refusé la requête ONVIF ({status}){reason}")
        };
        Err(SoapError { message, refused: true })
    }

    /// Appel SOAP authentifié si des identifiants sont connus.
    async fn call(
        &self,
        url: &Url,
        action: &str,
        to: Option<&str>,
        body: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let secure = self.secure.load(Ordering::Relaxed);
        match self.post(url, action, to, body, timeout, secure).await {
            Ok(xml) => Ok(xml),
            Err(e) if secure && e.refused => match self.post(url, action, to, body, timeout, false).await {
                Ok(xml) => {
                    self.secure.store(false, Ordering::Relaxed);
                    Ok(xml)
                }
                Err(_) => Err(e.message),
            },
            Err(e) => Err(e.message),
        }
    }

    pub async fn supported_detections(&self) -> Result<Vec<Detection>, String> {
        let xml = self
            .call(
                &self.events,
                &format!("{NS_EVENTS}/EventPortType/GetEventPropertiesRequest"),
                None,
                &format!(r#"<GetEventProperties xmlns="{NS_EVENTS}"/>"#),
                SOAP_TIMEOUT,
            )
            .await?;
        Ok(supported_detections(&xml))
    }

    pub async fn create_pull_point(&self) -> Result<Subscription, String> {
        let xml = self
            .call(
                &self.events,
                &format!("{NS_EVENTS}/EventPortType/CreatePullPointSubscriptionRequest"),
                None,
                &format!(
                    r#"<CreatePullPointSubscription xmlns="{NS_EVENTS}"><InitialTerminationTime>PT{SUBSCRIPTION_SECONDS}S</InitialTerminationTime></CreatePullPointSubscription>"#
                ),
                SOAP_TIMEOUT,
            )
            .await
            .map_err(|e| format!("abonnement aux événements refusé : {e}"))?;
        let address = elements(&xml, "SubscriptionReference")
            .first()
            .and_then(|r| text(r.inner, "Address"))
            .ok_or("la caméra n'a pas fourni d'adresse d'abonnement")?;
        let url = self.rebase(&address, false).ok_or("adresse d'abonnement invalide")?;
        Ok(Subscription { url, address })
    }

    pub async fn pull(&self, sub: &Subscription) -> Result<Vec<OnvifEvent>, String> {
        let xml = self
            .call(
                &sub.url,
                &format!("{NS_EVENTS}/PullPointSubscription/PullMessagesRequest"),
                Some(&sub.address),
                &format!(
                    r#"<PullMessages xmlns="{NS_EVENTS}"><Timeout>PT{PULL_TIMEOUT_SECONDS}S</Timeout><MessageLimit>32</MessageLimit></PullMessages>"#
                ),
                Duration::from_secs(PULL_TIMEOUT_SECONDS + 5),
            )
            .await?;
        Ok(parse_events(&xml))
    }

    pub async fn renew(&self, sub: &Subscription) -> Result<(), String> {
        self.call(
            &sub.url,
            "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager/RenewRequest",
            Some(&sub.address),
            &format!(r#"<Renew xmlns="{NS_WSN}"><TerminationTime>PT{SUBSCRIPTION_SECONDS}S</TerminationTime></Renew>"#),
            SOAP_TIMEOUT,
        )
        .await
        .map(|_| ())
    }

    pub async fn unsubscribe(&self, sub: &Subscription) -> Result<(), String> {
        self.call(
            &sub.url,
            "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager/UnsubscribeRequest",
            Some(&sub.address),
            &format!(r#"<Unsubscribe xmlns="{NS_WSN}"/>"#),
            Duration::from_secs(3),
        )
        .await
        .map(|_| ())
    }

    /// Adresse de la photo instantanée du premier profil vidéo.
    pub async fn snapshot_uri(&self) -> Result<Url, String> {
        let profiles = self
            .call(
                &self.media,
                &format!("{NS_MEDIA}/GetProfiles"),
                None,
                &format!(r#"<GetProfiles xmlns="{NS_MEDIA}"/>"#),
                SOAP_TIMEOUT,
            )
            .await?;
        let token = elements(&profiles, "Profiles")
            .first()
            .and_then(|p| attr(p.attrs, "token"))
            .ok_or("aucun profil vidéo ONVIF")?;
        let xml = self
            .call(
                &self.media,
                &format!("{NS_MEDIA}/GetSnapshotUri"),
                None,
                &format!(
                    r#"<GetSnapshotUri xmlns="{NS_MEDIA}"><ProfileToken>{}</ProfileToken></GetSnapshotUri>"#,
                    escape(&token)
                ),
                SOAP_TIMEOUT,
            )
            .await
            .map_err(|e| format!("photo instantanée non prise en charge : {e}"))?;
        let uri = text(&xml, "Uri").ok_or("photo instantanée non prise en charge par la caméra")?;
        self.rebase(&uri, true)
            .ok_or_else(|| "adresse de photo invalide".to_string())
    }

    /// Image JPEG (authentification Digest ou Basic si la caméra l'exige).
    pub async fn fetch_snapshot(&self, url: &Url) -> Result<Vec<u8>, String> {
        let send = |auth: Option<String>| {
            let mut req = self.http.get(url.clone()).timeout(SNAPSHOT_TIMEOUT);
            if let Some(a) = auth {
                req = req.header(AUTHORIZATION, a);
            }
            req.send()
        };
        let mut resp = send(None).await.map_err(http_error)?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            let Some((user, password)) = &self.creds else {
                return Err("photo protégée : renseignez les identifiants de la caméra".into());
            };
            let challenges: Vec<String> = resp
                .headers()
                .get_all(WWW_AUTHENTICATE)
                .iter()
                .filter_map(|v| v.to_str().ok().map(str::to_string))
                .collect();
            let uri = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_string(),
            };
            let cnonce = to_hex(&random_bytes::<8>());
            let auth = challenges
                .iter()
                .find_map(|c| digest_authorization(c, user, password, "GET", &uri, &cnonce))
                .or_else(|| {
                    challenges
                        .iter()
                        .any(|c| c.trim_start().to_ascii_lowercase().starts_with("basic"))
                        .then(|| format!("Basic {}", base64(format!("{user}:{password}").as_bytes())))
                })
                .ok_or("méthode d'authentification de la photo non prise en charge")?;
            resp = send(Some(auth)).await.map_err(http_error)?;
            if resp.status() == StatusCode::UNAUTHORIZED {
                return Err("photo refusée : vérifiez les identifiants de la caméra".into());
            }
        }
        if !resp.status().is_success() {
            return Err(format!("la caméra a répondu {} à la demande de photo", resp.status()));
        }
        let bytes = read_limited(resp, MAX_SNAPSHOT).await?;
        if !bytes.starts_with(&[0xFF, 0xD8]) {
            return Err("la caméra n'a pas renvoyé d'image JPEG".into());
        }
        Ok(bytes)
    }

    pub async fn snapshot(&self) -> Result<Vec<u8>, String> {
        let url = self.snapshot_uri().await?;
        self.fetch_snapshot(&url).await
    }
}

/// Résultat du test ONVIF d'une caméra.
#[derive(Debug, Clone, Serialize, Default)]
pub struct OnvifProbe {
    pub ok: bool,
    pub port: u16,
    pub detections: Vec<Detection>,
    /// Taille de la photo obtenue (octets).
    pub snapshot_bytes: Option<usize>,
    pub message: String,
}

pub async fn probe(host: &str, port: u16, pinned: SocketAddr, creds: Option<(String, Option<String>)>) -> OnvifProbe {
    let mut result = OnvifProbe {
        port,
        ..OnvifProbe::default()
    };
    let client = match OnvifClient::connect(host, port, pinned, creds).await {
        Ok(c) => c,
        Err(e) => {
            result.message = e;
            return result;
        }
    };
    let mut notes = Vec::new();
    match client.supported_detections().await {
        Ok(d) => {
            result.ok = !d.is_empty();
            result.detections = d;
        }
        Err(e) => notes.push(format!("événements : {e}")),
    }
    match client.snapshot().await {
        Ok(bytes) => result.snapshot_bytes = Some(bytes.len()),
        Err(e) => notes.push(format!("photo : {e}")),
    }
    let found: Vec<&str> = result.detections.iter().map(|d| d.label()).collect();
    result.message = match (found.is_empty(), notes.is_empty()) {
        (false, true) => format!("Détection disponible : {}", found.join(", ")),
        (false, false) => format!("Détection disponible : {} ({})", found.join(", "), notes.join(" ; ")),
        (true, true) => "Service ONVIF joignable, mais aucun événement de mouvement annoncé".into(),
        (true, false) => notes.join(" ; "),
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULL_RESPONSE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://www.w3.org/2003/05/soap-envelope" xmlns:tev="http://www.onvif.org/ver10/events/wsdl" xmlns:wsnt="http://docs.oasis-open.org/wsn/b-2" xmlns:tt="http://www.onvif.org/ver10/schema" xmlns:tns1="http://www.onvif.org/ver10/topics">
<SOAP-ENV:Body><tev:PullMessagesResponse>
<tev:CurrentTime>2026-10-27T15:46:59Z</tev:CurrentTime>
<wsnt:NotificationMessage>
<wsnt:Topic Dialect="http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet">tns1:RuleEngine/CellMotionDetector/Motion</wsnt:Topic>
<wsnt:Message><tt:Message UtcTime="2026-10-27T15:47:00Z" PropertyOperation="Changed">
<tt:Source><tt:SimpleItem Name="VideoSourceConfigurationToken" Value="VideoSourceToken"/><tt:SimpleItem Name="Rule" Value="MyMotionDetectorRule"/></tt:Source>
<tt:Data><tt:SimpleItem Name="IsMotion" Value="true"/></tt:Data>
</tt:Message></wsnt:Message>
</wsnt:NotificationMessage>
<wsnt:NotificationMessage>
<wsnt:Topic Dialect="http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet">tns1:UserAlarm/IVA/HumanShapeDetect</wsnt:Topic>
<wsnt:Message><tt:Message UtcTime="2026-10-27T15:47:01Z" PropertyOperation="Initialized">
<tt:Source><tt:SimpleItem Name="VideoSourceConfigurationToken" Value="VideoSourceToken"/></tt:Source>
<tt:Data><tt:SimpleItem Name="State" Value='false'/></tt:Data>
</tt:Message></wsnt:Message>
</wsnt:NotificationMessage>
<wsnt:NotificationMessage>
<wsnt:Topic>tns1:Device/HardwareFailure/StorageFailure</wsnt:Topic>
<wsnt:Message><tt:Message><tt:Data><tt:SimpleItem Name="Failed" Value="true"/></tt:Data></tt:Message></wsnt:Message>
</wsnt:NotificationMessage>
</tev:PullMessagesResponse></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;

    #[test]
    fn motion_and_person_events_are_parsed() {
        assert_eq!(
            parse_events(PULL_RESPONSE),
            vec![
                OnvifEvent {
                    detection: Detection::Motion,
                    active: true,
                    initial: false
                },
                OnvifEvent {
                    detection: Detection::Person,
                    active: false,
                    initial: true
                },
            ]
        );
        assert!(
            parse_events("<tev:PullMessagesResponse><tev:CurrentTime>x</tev:CurrentTime></tev:PullMessagesResponse>")
                .is_empty()
        );
    }

    #[test]
    fn topics_map_to_detections() {
        assert_eq!(detection_for("tns1:VideoSource/MotionAlarm"), Some(Detection::Motion));
        assert_eq!(
            detection_for("tns1:RuleEngine/PeopleDetector/People"),
            Some(Detection::Person)
        );
        assert_eq!(detection_for("tns1:RuleEngine/TamperDetector/Tamper"), None);
    }

    #[test]
    fn nested_elements_with_same_local_name() {
        let xml = r#"<a:Message x="1"><b:Message y='2'>in<b:Message/></b:Message></a:Message><c:Other/>"#;
        let found = elements(xml, "Message");
        assert_eq!(found.len(), 1);
        assert_eq!(attr(found[0].attrs, "x").as_deref(), Some("1"));
        let inner = elements(found[0].inner, "Message");
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].inner, "in<b:Message/>");
        assert!(elements(r#"<tt:MessageDescription/>"#, "Message").is_empty());
        assert_eq!(
            text("<x:Uri> http://a/b?x=1&amp;y=2 </x:Uri>", "Uri").as_deref(),
            Some("http://a/b?x=1&y=2")
        );
    }

    #[test]
    fn capabilities_and_clock_are_read() {
        let caps = r#"<tds:Capabilities><tt:Analytics><tt:XAddr>http://192.168.1.196:80/onvif/Analytics</tt:XAddr></tt:Analytics>
            <tt:Events><tt:XAddr>http://192.168.1.196:80/onvif/Events</tt:XAddr><tt:WSPullPointSupport>false</tt:WSPullPointSupport></tt:Events>
            <tt:Media><tt:XAddr>http://10.0.0.9:8000/onvif/Media</tt:XAddr></tt:Media></tds:Capabilities>"#;
        assert_eq!(
            capability_xaddr(caps, "Events").as_deref(),
            Some("http://192.168.1.196:80/onvif/Events")
        );
        assert_eq!(
            capability_xaddr(caps, "Media").as_deref(),
            Some("http://10.0.0.9:8000/onvif/Media")
        );
        let time = "<tt:UTCDateTime><tt:Time><tt:Hour>15</tt:Hour><tt:Minute>46</tt:Minute><tt:Second>21</tt:Second></tt:Time>\
            <tt:Date><tt:Year>2026</tt:Year><tt:Month>10</tt:Month><tt:Day>27</tt:Day></tt:Date></tt:UTCDateTime>";
        assert_eq!(
            parse_camera_time(time).unwrap().to_rfc3339(),
            "2026-10-27T15:46:21+00:00"
        );
        let props = "<wstop:TopicSet><tns1:RuleEngine><tt:CellMotionDetector><tt:Motion wstop:topic=\"true\"/></tt:CellMotionDetector></tns1:RuleEngine>\
            <tns1:UserAlarm><tns1:IVA><tns1:HumanShapeDetect wstop:topic=\"true\"/></tns1:IVA></tns1:UserAlarm></wstop:TopicSet>";
        assert_eq!(supported_detections(props), vec![Detection::Motion, Detection::Person]);
    }

    #[test]
    fn camera_addresses_are_pinned_to_the_configured_host() {
        let client = OnvifClient {
            http: reqwest::Client::new(),
            base: Url::parse("http://192.168.1.196:80/").unwrap(),
            device: Url::parse("http://192.168.1.196/onvif/device_service").unwrap(),
            events: Url::parse("http://192.168.1.196/onvif/device_service").unwrap(),
            media: Url::parse("http://192.168.1.196/onvif/device_service").unwrap(),
            creds: None,
            clock_offset: chrono::Duration::zero(),
            secure: AtomicBool::new(false),
        };
        let sub = client
            .rebase(
                "http://169.254.169.254:8080/onvif/device_service?session=70555511",
                false,
            )
            .unwrap();
        assert_eq!(
            sub.as_str(),
            "http://192.168.1.196/onvif/device_service?session=70555511"
        );
        let snap = client
            .rebase("http://10.0.0.1:8081/cgi-bin/snapshot.cgi", true)
            .unwrap();
        assert_eq!(snap.as_str(), "http://192.168.1.196:8081/cgi-bin/snapshot.cgi");
        assert!(client.rebase("file:///etc/passwd", true).is_none());
    }

    #[test]
    fn ws_security_digest_matches_reference() {
        // printf '0123456789abcdef2026-10-27T15:46:52Zsecret' | openssl sha1 -binary | base64
        assert_eq!(
            password_digest(b"0123456789abcdef", "2026-10-27T15:46:52Z", "secret"),
            "pDlpBHe3VJlWQhV12+gftb45GBM="
        );
    }

    #[test]
    fn http_digest_answers_the_challenge() {
        let header = digest_authorization(
            r#"Digest realm="cam", qop="auth,auth-int", nonce="abc123", opaque="xyz""#,
            "admin",
            "secret",
            "GET",
            "/cgi-bin/snapshot.cgi",
            "cnonce42",
        )
        .unwrap();
        assert!(
            header.contains(r#"response="5a13b9fa0c829c6d1e6bfe1e2525a049""#),
            "{header}"
        );
        assert!(header.contains("qop=auth, nc=00000001") && header.contains(r#"opaque="xyz""#));
        assert!(
            digest_authorization(
                r#"Digest realm="cam", nonce="n", algorithm=SHA-256"#,
                "a",
                "b",
                "GET",
                "/",
                "c"
            )
            .is_none()
        );
        assert!(digest_authorization(r#"Basic realm="cam""#, "a", "b", "GET", "/", "c").is_none());
    }
}
