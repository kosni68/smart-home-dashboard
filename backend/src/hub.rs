//! Diffusion temps réel vers les clients WebSocket.
//!
//! Chaque message est sérialisé une seule fois (`{"type": ..., "data": ...}`)
//! puis partagé entre tous les abonnés. Le canal est borné : un client trop
//! lent reçoit un message `lagged` et doit recharger ses données.

use std::sync::Arc;

use serde::Serialize;
use serde_json::json;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Arc<str>>,
}

impl Hub {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    /// Publie un message ; sans abonné, il est simplement ignoré.
    pub fn publish<T: Serialize + ?Sized>(&self, kind: &str, data: &T) {
        if self.tx.receiver_count() == 0 {
            return;
        }
        match serde_json::to_string(&json!({ "type": kind, "data": data })) {
            Ok(text) => {
                let _ = self.tx.send(Arc::from(text));
            }
            Err(err) => tracing::warn!(error = %err, kind, "message temps réel non sérialisable"),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<str>> {
        self.tx.subscribe()
    }

    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscribers_receive_typed_messages() {
        let hub = Hub::new(8);
        let mut rx = hub.subscribe();
        hub.publish("measurement", &json!({"value": 21.5}));
        let msg = rx.recv().await.unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(parsed["type"], "measurement");
        assert_eq!(parsed["data"]["value"], 21.5);
    }

    #[test]
    fn publishing_without_subscribers_is_a_noop() {
        let hub = Hub::new(8);
        hub.publish("event", &json!({}));
        assert_eq!(hub.subscriber_count(), 0);
    }
}
