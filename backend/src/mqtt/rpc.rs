//! Appels RPC aux modules Shelly Gen2/Gen3 par MQTT.
//!
//! La requête `{"id", "src", "method", "params"}` est publiée sur
//! `<préfixe>/rpc` ; le module répond sur `<src>/rpc` avec le même `id` et
//! `result` ou `error` (`{"code", "message"}`). Toutes les requêtes portent le
//! même `src` ([`RPC_SRC`]) : le topic de réponse est souscrit en permanence
//! (voir [`crate::mqtt::desired_filters`]) et chaque réponse est remise à
//! l'appel en attente de son `id`. Une réponse tardive ou inconnue est ignorée.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::topic::validate_topic_name;
use crate::devices::CommandPublisher;

/// Source des requêtes : les modules répondent sur `<RPC_SRC>/rpc`.
pub const RPC_SRC: &str = "smart-home-dashboard-rpc";

/// Topic des réponses aux requêtes RPC.
pub fn response_topic() -> String {
    format!("{RPC_SRC}/rpc")
}

/// Longueur maximale d'un préfixe de topic Shelly (`topic_prefix`).
pub const MAX_PREFIX_LEN: usize = 300;

/// Vérifie un préfixe de topic Shelly (`<préfixe>/rpc` doit être publiable).
pub fn validate_prefix(prefix: &str) -> Result<(), String> {
    if prefix.is_empty() {
        return Err("préfixe vide".into());
    }
    if prefix.trim() != prefix {
        return Err("espaces en début ou en fin interdits".into());
    }
    if prefix.len() > MAX_PREFIX_LEN {
        return Err(format!("{MAX_PREFIX_LEN} caractères maximum"));
    }
    if prefix.starts_with('$') {
        return Err("les topics commençant par $ sont réservés au broker".into());
    }
    if prefix.ends_with('/') {
        return Err("sans « / » final".into());
    }
    validate_topic_name(&format!("{prefix}/rpc"))
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RpcError {
    /// Requête non envoyée (broker déconnecté, envoi refusé).
    #[error("requête non envoyée : {0}")]
    NotSent(String),
    #[error("aucune réponse du module en {0} s")]
    Timeout(u64),
    /// Erreur renvoyée par le module.
    #[error("le module a refusé la requête : {message} (code {code})")]
    Device { code: i64, message: String },
    #[error("réponse du module illisible : {0}")]
    InvalidResponse(String),
}

type Reply = Result<Value, RpcError>;

/// Client RPC partagé : identifiants des requêtes et appels en attente.
pub struct RpcClient {
    publisher: Arc<dyn CommandPublisher>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
}

/// Retire l'appel de la liste d'attente quel que soit son dénouement.
struct PendingGuard<'a> {
    client: &'a RpcClient,
    id: u64,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.client.pending.lock().expect("verrou RPC").remove(&self.id);
    }
}

impl RpcClient {
    pub fn new(publisher: Arc<dyn CommandPublisher>) -> Self {
        Self {
            publisher,
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// Envoie `method` au module de préfixe `prefix` et attend son résultat.
    pub async fn call(&self, prefix: &str, method: &str, params: Value, timeout: Duration) -> Reply {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().expect("verrou RPC").insert(id, tx);
        let _guard = PendingGuard { client: self, id };
        let request = json!({ "id": id, "src": RPC_SRC, "method": method, "params": params });
        self.publisher
            .publish(&format!("{prefix}/rpc"), request.to_string().into_bytes(), 1, false)
            .await
            .map_err(RpcError::NotSent)?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(reply)) => reply,
            // Expéditeur abandonné : ne se produit pas tant que l'appel est en attente.
            Ok(Err(_)) => Err(RpcError::InvalidResponse("réponse perdue".into())),
            Err(_) => Err(RpcError::Timeout(timeout.as_secs())),
        }
    }

    /// Remet une réponse reçue sur [`response_topic`] à l'appel qui l'attend.
    pub fn handle_response(&self, payload: &[u8]) {
        let Ok(frame) = serde_json::from_slice::<Value>(payload) else {
            tracing::debug!("réponse RPC illisible ignorée");
            return;
        };
        let Some(id) = frame.get("id").and_then(Value::as_u64) else {
            return;
        };
        let Some(tx) = self.pending.lock().expect("verrou RPC").remove(&id) else {
            tracing::debug!(id, "réponse RPC sans requête en attente ignorée");
            return;
        };
        let _ = tx.send(parse_reply(&frame));
    }

    /// Nombre d'appels en attente (tests).
    pub fn pending(&self) -> usize {
        self.pending.lock().expect("verrou RPC").len()
    }
}

fn parse_reply(frame: &Value) -> Reply {
    if let Some(error) = frame.get("error") {
        return Err(RpcError::Device {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("erreur inconnue")
                .to_string(),
        });
    }
    frame
        .get("result")
        .cloned()
        .ok_or_else(|| RpcError::InvalidResponse("ni « result » ni « error »".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::RecordingPublisher;

    fn client() -> (Arc<RpcClient>, Arc<RecordingPublisher>) {
        let publisher = Arc::new(RecordingPublisher::default());
        (Arc::new(RpcClient::new(publisher.clone())), publisher)
    }

    /// Attend la requête publiée et renvoie son topic et son contenu.
    async fn sent(publisher: &RecordingPublisher, index: usize) -> (String, Value) {
        for _ in 0..100 {
            if let Some((topic, payload)) = publisher.published.lock().unwrap().get(index).cloned() {
                return (topic, serde_json::from_str(&payload).unwrap());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("aucune requête publiée");
    }

    #[test]
    fn prefixes_must_be_publishable() {
        assert!(validate_prefix("shellycamera-a0b1c2").is_ok());
        assert!(validate_prefix("cameras/chambre").is_ok());
        for bad in ["", "cam/+", "cam/#", "cam/", " cam", "$SYS"] {
            assert!(validate_prefix(bad).is_err(), "{bad:?}");
        }
        assert!(validate_prefix(&"a".repeat(MAX_PREFIX_LEN + 1)).is_err());
    }

    #[tokio::test]
    async fn replies_are_matched_by_id() {
        let (rpc, publisher) = client();
        let call = tokio::spawn({
            let rpc = rpc.clone();
            async move {
                rpc.call(
                    "cameras/chambre",
                    "Camera.GetConfig",
                    json!({"id": 0}),
                    Duration::from_secs(2),
                )
                .await
            }
        });
        let (topic, request) = sent(&publisher, 0).await;
        assert_eq!(topic, "cameras/chambre/rpc");
        assert_eq!(request["src"], RPC_SRC);
        assert_eq!(request["method"], "Camera.GetConfig");
        assert_eq!(request["params"], json!({"id": 0}));
        let id = request["id"].as_u64().unwrap();

        // Réponse à une autre requête puis message illisible : ignorés.
        rpc.handle_response(json!({"id": id + 100, "result": {}}).to_string().as_bytes());
        rpc.handle_response(b"pas du json");
        rpc.handle_response(
            json!({"id": id, "src": "shellycamera-a0b1c2", "dst": RPC_SRC, "result": {"night_vision": {"mode": "auto"}}})
                .to_string()
                .as_bytes(),
        );
        let reply = call.await.unwrap().unwrap();
        assert_eq!(reply["night_vision"]["mode"], "auto");
        assert_eq!(rpc.pending(), 0);
    }

    #[tokio::test]
    async fn device_errors_are_reported() {
        let (rpc, publisher) = client();
        let call = tokio::spawn({
            let rpc = rpc.clone();
            async move {
                rpc.call("cam", "Camera.SetConfig", json!({}), Duration::from_secs(2))
                    .await
            }
        });
        let id = sent(&publisher, 0).await.1["id"].as_u64().unwrap();
        rpc.handle_response(
            json!({"id": id, "error": {"code": -103, "message": "Invalid argument 'mode'"}})
                .to_string()
                .as_bytes(),
        );
        let err = call.await.unwrap().unwrap_err();
        assert_eq!(
            err,
            RpcError::Device {
                code: -103,
                message: "Invalid argument 'mode'".into()
            }
        );
        assert!(err.to_string().contains("Invalid argument"));
    }

    #[tokio::test]
    async fn silent_modules_time_out_and_unsent_requests_fail() {
        let (rpc, publisher) = client();
        let err = rpc
            .call("cam", "Camera.GetConfig", json!({"id": 0}), Duration::from_millis(30))
            .await
            .unwrap_err();
        assert!(matches!(err, RpcError::Timeout(_)));
        assert_eq!(rpc.pending(), 0, "appel retiré après le délai");

        *publisher.fail_with.lock().unwrap() = Some("broker MQTT non connecté".into());
        let err = rpc
            .call("cam", "Camera.GetConfig", json!({"id": 0}), Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(err, RpcError::NotSent("broker MQTT non connecté".into()));
        assert_eq!(rpc.pending(), 0);
    }

    #[test]
    fn replies_without_result_or_error_are_invalid() {
        assert!(matches!(
            parse_reply(&json!({"id": 1})),
            Err(RpcError::InvalidResponse(_))
        ));
        assert_eq!(parse_reply(&json!({"id": 1, "result": null})), Ok(Value::Null));
    }
}
