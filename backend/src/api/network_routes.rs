//! Scanner d'adresses IP du réseau local : état du dernier scan, lancement et
//! interruption (administrateurs).

use std::net::{IpAddr, Ipv4Addr};

use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    auth::Admin,
    cameras, devices,
    error::{ApiJson, AppError, AppResult},
    events::{Category, NewEvent, Severity},
    netscan::{self, Host, ScanView},
    state::AppState,
};

/// Appareils déjà configurés, par hôte : broker MQTT puis caméras.
async fn known_hosts(state: &AppState) -> AppResult<Vec<(String, String)>> {
    let mut known = Vec::new();
    let mqtt = state.settings.get().mqtt.host;
    if !mqtt.is_empty() {
        known.push((mqtt, "Broker MQTT".to_string()));
    }
    for cam in cameras::list_cameras(&state.db).await? {
        if let Some(host) = Url::parse(&cam.stream_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
        {
            known.push((host, format!("Caméra « {} »", cam.name)));
        }
    }
    Ok(known)
}

/// Équipements et topics MQTT qu'ils utilisent : liaisons de mesure, topics
/// de commande et d'état de leur configuration.
async fn equipment_topics(state: &AppState) -> AppResult<Vec<(String, Vec<String>)>> {
    let bindings = devices::list_bindings(&state.db, None).await?;
    Ok(devices::list_devices(&state.db, None, None)
        .await?
        .into_iter()
        .map(|d| {
            let mut topics: Vec<String> = bindings
                .iter()
                .filter(|b| b.device_id == d.id)
                .map(|b| b.topic.clone())
                .collect();
            if let Some(config) = d.config.as_object() {
                topics.extend(
                    config
                        .iter()
                        .filter(|(key, _)| key.ends_with("topic"))
                        .filter_map(|(_, v)| v.as_str().map(str::to_string)),
                );
            }
            (d.name, topics)
        })
        .collect())
}

/// Équipements du tableau de bord qui utilisent les topics MQTT de l'appareil.
fn equipment_label(host: &Host, equipment: &[(String, Vec<String>)]) -> Option<String> {
    let ids = host.mqtt_ids();
    let names: Vec<String> = equipment
        .iter()
        .filter(|(_, topics)| {
            topics
                .iter()
                .any(|t| ids.iter().any(|id| netscan::topic_mentions(t, id)))
        })
        .map(|(name, _)| format!("« {name} »"))
        .collect();
    match names.as_slice() {
        [] => None,
        [one] => Some(format!("Équipement {one}")),
        _ => Some(format!("Équipements {}", names.join(", "))),
    }
}

pub async fn status(State(state): State<AppState>, Admin(_): Admin) -> AppResult<Json<Value>> {
    let known = known_hosts(&state).await?;
    let mut scan = state.netscan.current().map(|scan| scan.view());
    // Équipements lus seulement si un appareil a des identifiants MQTT.
    let equipment = match &scan {
        Some(view) if view.hosts.iter().any(|h| !h.mqtt_ids().is_empty()) => equipment_topics(&state).await?,
        _ => Vec::new(),
    };
    for host in scan.iter_mut().flat_map(|view| view.hosts.iter_mut()) {
        let ip = host.ip.to_string();
        let label = known
            .iter()
            .find(|(h, _)| *h == ip)
            .map(|(_, label)| label.clone())
            .or_else(|| equipment_label(host, &equipment));
        host.known = label;
    }
    let known_ips: Vec<Ipv4Addr> = known.iter().filter_map(|(h, _)| h.parse().ok()).collect();
    Ok(Json(json!({
        "scan": scan,
        "suggestions": netscan::suggestions(state.network.allowed(), &known_ips),
        "allowed_networks": state.network.allowed().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "max_hosts": netscan::MAX_HOSTS,
        "ports": netscan::PORTS
            .iter()
            .map(|&(port, service)| json!({ "port": port, "service": service }))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct ScanInput {
    pub target: String,
}

/// Lance le scan en tâche de fond ; un seul scan à la fois.
pub async fn start(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<ScanInput>,
) -> AppResult<(StatusCode, Json<ScanView>)> {
    let addrs = netscan::parse_target(&input.target).map_err(|e| AppError::field("target", e))?;
    if let Some(err) = addrs
        .iter()
        .find_map(|ip| state.network.check_ip(IpAddr::V4(*ip)).err())
    {
        return Err(AppError::field("target", err));
    }
    let target = input.target.trim().to_string();
    let scan = state
        .netscan
        .begin(target.clone(), addrs.len(), state.shutdown.child_token())
        .ok_or_else(|| AppError::Conflict("un scan réseau est déjà en cours".into()))?;
    state.events.emit(NewEvent::new(
        Category::Security,
        Severity::Info,
        format!("user:{}", user.username),
        format!("Scan réseau lancé sur {target} ({} adresse(s))", addrs.len()),
    ));
    let view = scan.view();
    tokio::spawn(netscan::run(scan, addrs));
    Ok((StatusCode::ACCEPTED, Json(view)))
}

/// Interrompt le scan en cours (sans effet s'il est déjà terminé).
pub async fn cancel(State(state): State<AppState>, Admin(_): Admin) -> AppResult<StatusCode> {
    state.netscan.cancel();
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netscan::Identity;

    fn host(identity: Identity) -> Host {
        Host {
            ip: Ipv4Addr::new(192, 168, 1, 165),
            hostname: None,
            latency_ms: 1.0,
            open_ports: Vec::new(),
            http_title: None,
            http_server: None,
            hint: None,
            identity,
            known: None,
        }
    }

    #[test]
    fn names_the_equipment_using_the_module_topics() {
        let equipment = vec![
            (
                "Volet du salon".to_string(),
                vec!["shellies/shellyswitch25-8CAAB55D6220/roller/0/command".to_string()],
            ),
            ("Portail".to_string(), vec!["maison/portail/rpc".to_string()]),
            (
                "Consommation portail".to_string(),
                vec!["maison/portail/status/switch:0".to_string()],
            ),
            ("Thermomètre".to_string(), vec!["zigbee2mqtt/salon".to_string()]),
        ];
        let gen1 = host(Identity {
            device_id: Some("shellyswitch25-8caab55d6220".into()),
            ..Identity::default()
        });
        assert_eq!(
            equipment_label(&gen1, &equipment).as_deref(),
            Some("Équipement « Volet du salon »")
        );
        let gen2 = host(Identity {
            device_id: Some("shellyplus1-a8032ab12345".into()),
            mqtt_prefix: Some("maison/portail".into()),
            ..Identity::default()
        });
        assert_eq!(
            equipment_label(&gen2, &equipment).as_deref(),
            Some("Équipements « Portail », « Consommation portail »")
        );
        assert_eq!(equipment_label(&host(Identity::default()), &equipment), None);
    }
}
