//! Pont Matter : commande vocale par Alexa, Google Home ou Apple Maison.
//!
//! Le pont est un service séparé (`matter-bridge/`) qui présente les
//! équipements choisis comme appareils Matter sur le réseau local et relaie
//! les commandes reçues vers ce backend. Aucun accès depuis Internet n'est
//! nécessaire : l'enceinte connectée commande le pont directement en local.
//!
//! Le pont s'authentifie par un jeton partagé (`MATTER_BRIDGE_TOKEN`) qui ne
//! donne accès qu'aux routes `/api/bridge/*` : lecture des seuls équipements
//! exposés, commandes de ces équipements (mêmes protections que depuis
//! l'interface), mode de la maison si son exposition est activée, et compte
//! rendu d'état du pont (codes d'appairage, assistants associés).

use std::sync::RwLock;

use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    crypto::sha256_hex,
    devices::{
        self,
        shutter::{PhysicalState, ShutterCapabilities, ShutterConfig},
        switch::{self, SwitchConfig},
    },
    error::{AppError, AppResult, FieldError, Validator},
    events::{Category, NewEvent, Severity},
    house::HouseMode,
    sensors::SensorHealth,
    state::AppState,
};

/// Source inscrite au journal pour les commandes reçues par le pont.
pub const SOURCE: &str = "matter";
/// Nombre maximal d'équipements exposés.
pub const MAX_EXPOSED_DEVICES: usize = 100;
/// Au-delà de ce délai sans compte rendu, le pont est considéré arrêté.
const OFFLINE_AFTER_SECONDS: i64 = 150;

/// Équipements présentés aux assistants vocaux (section `matter` des paramètres).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MatterSettings {
    /// Interrupteurs « Mode présent », « Mode absent » et « Mode vacances ».
    pub expose_house_modes: bool,
    /// Prises, volets et capteurs (température, humidité) exposés.
    pub devices: Vec<Uuid>,
}

pub fn validate_settings(s: &MatterSettings) -> Vec<FieldError> {
    let mut v = Validator::new();
    v.check(
        s.devices.len() <= MAX_EXPOSED_DEVICES,
        "devices",
        format!("{MAX_EXPOSED_DEVICES} équipements maximum"),
    );
    let mut ids = s.devices.clone();
    ids.sort_unstable();
    ids.dedup();
    v.check(ids.len() == s.devices.len(), "devices", "équipement en double");
    v.into_errors()
}

/// Vérifie que chaque équipement exposé existe et peut être présenté.
pub async fn check_devices(app: &AppState, s: &MatterSettings) -> AppResult<()> {
    for id in &s.devices {
        let device = devices::get_device(&app.db, *id)
            .await?
            .ok_or_else(|| AppError::field("devices", format!("équipement introuvable : {id}")))?;
        if device.kind == "energy_meter" {
            return Err(AppError::field(
                "devices",
                format!("« {} » : les compteurs d'énergie ne sont pas exposés", device.name),
            ));
        }
        if device.kind == devices::climate::KIND {
            return Err(AppError::field(
                "devices",
                format!(
                    "« {} » : les climatiseurs ne sont pas encore exposés à la commande vocale",
                    device.name
                ),
            ));
        }
        // Une ouverture à la voix, sans code, ouvrirait la maison à quiconque
        // se fait entendre de l'enceinte.
        if devices::gate::is_gate_kind(&device.kind) {
            return Err(AppError::field(
                "devices",
                format!(
                    "« {} » : les portes de garage et portails ne sont pas exposés à la commande vocale",
                    device.name
                ),
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Authentification du pont
// ---------------------------------------------------------------------------

/// Requête authentifiée par le jeton du pont (`Authorization: Bearer …`).
pub struct Bridge;

impl FromRequestParts<AppState> for Bridge {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some(expected) = &state.config.matter_bridge_token else {
            return Err(AppError::NotFound(
                "pont Matter non configuré (MATTER_BRIDGE_TOKEN)".into(),
            ));
        };
        let provided = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        match provided {
            Some(token) if tokens_match(token, expected.expose()) => Ok(Self),
            _ => Err(AppError::Unauthorized),
        }
    }
}

/// Comparaison en temps constant (condensats de longueur fixe).
fn tokens_match(provided: &str, expected: &str) -> bool {
    let (a, b) = (sha256_hex(provided), sha256_hex(expected));
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------------------
// Équipements exposés
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct BridgeSnapshot {
    pub house_mode: HouseMode,
    pub expose_house_modes: bool,
    pub devices: Vec<BridgeDevice>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeDevice {
    pub id: Uuid,
    pub name: String,
    #[serde(flatten)]
    pub kind: BridgeDeviceKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BridgeDeviceKind {
    Switch {
        on: Option<bool>,
    },
    Shutter {
        capabilities: ShutterCapabilities,
        /// 0 (fermé) à 100 (ouvert).
        position: Option<f64>,
        state: Option<PhysicalState>,
    },
    /// Capteur : seules les mesures déjà reçues sont présentes.
    Sensor {
        reachable: bool,
        temperature: Option<f64>,
        humidity: Option<f64>,
    },
}

/// Équipements exposés, activés et commandables, avec leur dernier état.
/// Un équipement supprimé ou incomplet est simplement ignoré.
pub async fn snapshot(app: &AppState) -> AppResult<BridgeSnapshot> {
    let settings = app.settings.get().matter;
    let now = Utc::now();
    let mut out = Vec::with_capacity(settings.devices.len());
    for id in &settings.devices {
        let Some(d) = devices::get_device(&app.db, *id).await? else {
            continue;
        };
        if !d.enabled {
            continue;
        }
        let state = app.devices.state_of(d.id);
        let kind = match d.kind.as_str() {
            "switch" => {
                let cfg: SwitchConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
                if !switch::missing(&cfg).is_empty() {
                    continue;
                }
                BridgeDeviceKind::Switch {
                    on: state.and_then(|s| s.on),
                }
            }
            "shutter" => {
                let caps: ShutterCapabilities = serde_json::from_value(d.capabilities.clone()).unwrap_or_default();
                let cfg: ShutterConfig = serde_json::from_value(d.config.clone()).unwrap_or_default();
                if cfg.command_topic.as_deref().is_none_or(str::is_empty) || !(caps.open || caps.close || caps.position)
                {
                    continue;
                }
                BridgeDeviceKind::Shutter {
                    capabilities: caps,
                    position: state.as_ref().and_then(|s| s.position),
                    state: state.and_then(|s| s.state),
                }
            }
            "energy_meter" | "garage_door" | "gate" | "climate" => continue,
            _ => {
                let Some(view) = app.sensors.view(d.id, now) else {
                    continue;
                };
                let value = |kind: &str| {
                    view.readings
                        .iter()
                        .find(|r| r.reading.kind == kind)
                        .map(|r| r.reading.value)
                };
                BridgeDeviceKind::Sensor {
                    reachable: !matches!(view.health, SensorHealth::Offline | SensorHealth::Disabled),
                    temperature: value("temperature"),
                    humidity: value("humidity"),
                }
            }
        };
        out.push(BridgeDevice {
            id: d.id,
            name: d.name,
            kind,
        });
    }
    Ok(BridgeSnapshot {
        house_mode: app.house.mode(),
        expose_house_modes: settings.expose_house_modes,
        devices: out,
    })
}

/// Seuls les équipements exposés peuvent être commandés par le pont.
pub fn ensure_exposed(app: &AppState, device_id: Uuid) -> AppResult<()> {
    if app.settings.get().matter.devices.contains(&device_id) {
        Ok(())
    } else {
        Err(AppError::NotFound("équipement non exposé au pont Matter".into()))
    }
}

/// Message temps réel relayé au pont : état des équipements exposés, mode de
/// la maison et changements de configuration (le pont relit alors la liste).
pub fn should_forward(message: &str, exposed: &[Uuid]) -> bool {
    #[derive(Deserialize)]
    struct Envelope {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        data: Data,
    }
    #[derive(Default, Deserialize)]
    struct Data {
        device_id: Option<Uuid>,
    }
    let Ok(envelope) = serde_json::from_str::<Envelope>(message) else {
        return false;
    };
    match envelope.kind.as_str() {
        "house_mode" | "config_changed" => true,
        "device_state" | "measurement" | "sensor_health" => {
            envelope.data.device_id.is_some_and(|id| exposed.contains(&id))
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Compte rendu d'état du pont
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairingCodes {
    /// Contenu du QR code (`MT:…`).
    pub qr: String,
    /// Code à saisir (11 ou 21 chiffres).
    pub manual: String,
}

/// Écosystème (contrôleur) associé au pont.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Fabric {
    pub vendor_id: u16,
    #[serde(default)]
    pub label: String,
}

impl Fabric {
    /// Nom de l'écosystème d'après l'identifiant de fabricant Matter.
    pub fn ecosystem(&self) -> String {
        let name = match self.vendor_id {
            0x1217 => "Amazon Alexa",
            0x6006 => "Google Home",
            0x1349 => "Apple Maison",
            0x110A => "SmartThings",
            0x134B => "Home Assistant",
            _ if self.label.is_empty() => return format!("Contrôleur 0x{:04X}", self.vendor_id),
            _ => return self.label.clone(),
        };
        name.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BridgeReport {
    pub version: String,
    pub commissioned: bool,
    /// Présents tant que le pont accepte un nouvel appairage.
    #[serde(default)]
    pub pairing: Option<PairingCodes>,
    #[serde(default)]
    pub fabrics: Vec<Fabric>,
    /// Appareils Matter présentés (équipements et modes).
    pub endpoints: u32,
}

pub fn validate_report(r: &BridgeReport) -> AppResult<()> {
    let mut v = Validator::new();
    v.check(r.version.len() <= 32, "version", "32 caractères maximum");
    if let Some(p) = &r.pairing {
        v.check(
            p.qr.starts_with("MT:") && p.qr.len() <= 64 && p.qr.chars().all(|c| c.is_ascii_graphic()),
            "pairing.qr",
            "contenu de QR code Matter invalide",
        );
        v.check(
            (11..=32).contains(&p.manual.len()) && p.manual.chars().all(|c| c.is_ascii_digit() || c == '-' || c == ' '),
            "pairing.manual",
            "code d'appairage invalide",
        );
    }
    v.check(r.fabrics.len() <= 16, "fabrics", "16 écosystèmes maximum");
    v.check(
        r.fabrics.iter().all(|f| f.label.chars().count() <= 32),
        "fabrics",
        "libellé trop long",
    );
    v.check(r.endpoints <= 1000, "endpoints", "valeur invalide");
    v.finish()
}

#[derive(Debug, Clone, Serialize)]
pub struct MatterStatus {
    /// Jeton du pont défini (`MATTER_BRIDGE_TOKEN`).
    pub configured: bool,
    pub online: bool,
    pub last_seen: Option<DateTime<Utc>>,
    pub report: Option<BridgeReport>,
    pub ecosystems: Vec<String>,
    /// QR code d'appairage (SVG), tant qu'un appairage est possible.
    pub qr_svg: Option<String>,
}

#[derive(Default)]
pub struct MatterService {
    last: RwLock<Option<(BridgeReport, DateTime<Utc>)>>,
}

impl MatterService {
    /// Enregistre le compte rendu du pont et journalise les associations.
    pub fn record(&self, app: &AppState, report: BridgeReport) {
        let previous = self
            .last
            .write()
            .expect("verrou pont Matter")
            .replace((report.clone(), Utc::now()))
            .map(|(r, _)| r);
        let before: Vec<Fabric> = previous.as_ref().map(|r| r.fabrics.clone()).unwrap_or_default();
        if previous.is_none() {
            app.events.emit(NewEvent::new(
                Category::System,
                Severity::Info,
                SOURCE,
                format!("Pont Matter connecté (version {})", report.version),
            ));
        } else {
            for added in report.fabrics.iter().filter(|f| !before.contains(f)) {
                app.events.emit(NewEvent::new(
                    Category::System,
                    Severity::Info,
                    SOURCE,
                    format!("Pont Matter associé à {}", added.ecosystem()),
                ));
            }
            for removed in before.iter().filter(|f| !report.fabrics.contains(f)) {
                app.events.emit(NewEvent::new(
                    Category::System,
                    Severity::Warning,
                    SOURCE,
                    format!("Pont Matter dissocié de {}", removed.ecosystem()),
                ));
            }
        }
        if previous.as_ref() != Some(&report) {
            app.hub
                .publish("matter_status", &json!({ "commissioned": report.commissioned }));
        }
    }

    pub fn status(&self, app: &AppState) -> MatterStatus {
        let last = self.last.read().expect("verrou pont Matter").clone();
        let now = Utc::now();
        let online = last
            .as_ref()
            .is_some_and(|(_, at)| (now - *at).num_seconds() <= OFFLINE_AFTER_SECONDS);
        let qr_svg = last
            .as_ref()
            .filter(|_| online)
            .and_then(|(r, _)| r.pairing.as_ref())
            .and_then(|p| crate::totp::qr_svg(&p.qr).ok());
        MatterStatus {
            configured: app.config.matter_bridge_token.is_some(),
            online,
            last_seen: last.as_ref().map(|(_, at)| *at),
            ecosystems: last
                .as_ref()
                .map(|(r, _)| r.fabrics.iter().map(Fabric::ecosystem).collect())
                .unwrap_or_default(),
            report: last.map(|(r, _)| r),
            qr_svg,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison() {
        assert!(tokens_match("un-jeton-suffisamment-long", "un-jeton-suffisamment-long"));
        assert!(!tokens_match(
            "un-jeton-suffisamment-lonG",
            "un-jeton-suffisamment-long"
        ));
        assert!(!tokens_match("", "un-jeton-suffisamment-long"));
    }

    #[test]
    fn settings_reject_duplicates_and_excess() {
        let id = Uuid::new_v4();
        let ok = MatterSettings {
            expose_house_modes: true,
            devices: vec![id, Uuid::new_v4()],
        };
        assert!(validate_settings(&ok).is_empty());
        let dup = MatterSettings {
            devices: vec![id, id],
            ..ok.clone()
        };
        assert_eq!(validate_settings(&dup)[0].field, "devices");
        let many = MatterSettings {
            devices: (0..=MAX_EXPOSED_DEVICES).map(|_| Uuid::new_v4()).collect(),
            ..ok
        };
        assert!(!validate_settings(&many).is_empty());
    }

    #[test]
    fn reports_are_validated() {
        let mut r = BridgeReport {
            version: "0.1.0".into(),
            commissioned: false,
            pairing: Some(PairingCodes {
                qr: "MT:Y.K90AFN00KA0648G00".into(),
                manual: "3497-011-2332".into(),
            }),
            fabrics: vec![],
            endpoints: 4,
        };
        assert!(validate_report(&r).is_ok());
        r.pairing.as_mut().unwrap().qr = "javascript:alert(1)".into();
        assert!(validate_report(&r).is_err());
    }

    #[test]
    fn only_exposed_devices_are_forwarded() {
        let exposed = Uuid::new_v4();
        let other = Uuid::new_v4();
        let msg = |kind: &str, id: Uuid| json!({ "type": kind, "data": { "device_id": id, "on": true } }).to_string();
        assert!(should_forward(&msg("device_state", exposed), &[exposed]));
        assert!(should_forward(&msg("measurement", exposed), &[exposed]));
        assert!(!should_forward(&msg("measurement", other), &[exposed]));
        assert!(
            !should_forward(&msg("event", exposed), &[exposed]),
            "journal non relayé"
        );
        assert!(should_forward(
            &json!({ "type": "house_mode", "data": { "mode": "away" } }).to_string(),
            &[]
        ));
        assert!(should_forward(
            &json!({ "type": "config_changed", "data": { "entity": "devices" } }).to_string(),
            &[]
        ));
        assert!(!should_forward("pas du json", &[exposed]));
    }

    #[test]
    fn ecosystems_are_named_by_vendor() {
        let f = |vendor_id, label: &str| Fabric {
            vendor_id,
            label: label.into(),
        };
        assert_eq!(f(0x1217, "").ecosystem(), "Amazon Alexa");
        assert_eq!(f(0x6006, "x").ecosystem(), "Google Home");
        assert_eq!(f(0xFFF1, "Ma maison").ecosystem(), "Ma maison");
        assert_eq!(f(0xFFF1, "").ecosystem(), "Contrôleur 0xFFF1");
    }
}
