//! Scanner d'adresses IP du réseau local : état du dernier scan, lancement et
//! interruption (administrateurs).

use std::net::{IpAddr, Ipv4Addr};

use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    auth::Admin,
    cameras,
    error::{ApiJson, AppError, AppResult},
    events::{Category, NewEvent, Severity},
    netscan::{self, ScanView},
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

pub async fn status(State(state): State<AppState>, Admin(_): Admin) -> AppResult<Json<Value>> {
    let known = known_hosts(&state).await?;
    let scan = state.netscan.current().map(|scan| {
        let mut view = scan.view();
        for host in &mut view.hosts {
            let ip = host.ip.to_string();
            host.known = known.iter().find(|(h, _)| *h == ip).map(|(_, label)| label.clone());
        }
        view
    });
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
