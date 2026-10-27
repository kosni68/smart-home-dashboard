//! Mémoire tampon des derniers messages MQTT reçus (page de diagnostic).
//! Conservée en mémoire uniquement ; les valeurs de clés sensibles
//! (password, token, secret...) sont masquées.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::sensors::decoder::{DecodedValue, FieldSuggestion, PayloadKind, TsSource, classify_payload, suggest_fields};

const RECENT_CAPACITY: usize = 300;
const TOPIC_CAPACITY: usize = 500;
const PREVIEW_MAX_CHARS: usize = 2048;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BindingResultStatus {
    Ok,
    Ignored,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct BindingResult {
    pub binding_id: Uuid,
    pub device_id: Uuid,
    pub device_name: String,
    pub status: BindingResultStatus,
    pub values: Vec<DecodedValue>,
    pub message: Option<String>,
    pub timestamp_source: Option<TsSource>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticEntry {
    pub id: u64,
    pub topic: String,
    pub received_at: DateTime<Utc>,
    pub retained: bool,
    pub qos: u8,
    pub payload_kind: PayloadKind,
    pub payload_size: usize,
    pub payload_preview: String,
    pub truncated: bool,
    pub results: Vec<BindingResult>,
    /// Champs numériques détectés (aide à la création d'une liaison).
    pub suggestions: Vec<FieldSuggestion>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsSnapshot {
    pub recent: Vec<DiagnosticEntry>,
    pub topics: Vec<DiagnosticEntry>,
    pub total_recorded: u64,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    recent: VecDeque<DiagnosticEntry>,
    per_topic: HashMap<String, DiagnosticEntry>,
}

#[derive(Default)]
pub struct Diagnostics {
    inner: Mutex<Inner>,
}

pub struct RawMessage<'a> {
    pub topic: &'a str,
    pub payload: &'a [u8],
    pub retained: bool,
    pub qos: u8,
    pub received_at: DateTime<Utc>,
}

impl Diagnostics {
    pub fn record(&self, msg: RawMessage<'_>, results: Vec<BindingResult>) {
        let payload_kind = classify_payload(msg.payload);
        let (payload_preview, truncated) = preview_payload(msg.payload, payload_kind);
        let suggestions = if payload_kind == PayloadKind::Json {
            suggest_fields(msg.payload)
        } else {
            Vec::new()
        };
        let mut inner = self.inner.lock().expect("verrou diagnostic");
        inner.next_id += 1;
        let entry = DiagnosticEntry {
            id: inner.next_id,
            topic: msg.topic.to_string(),
            received_at: msg.received_at,
            retained: msg.retained,
            qos: msg.qos,
            payload_kind,
            payload_size: msg.payload.len(),
            payload_preview,
            truncated,
            results,
            suggestions,
        };
        if inner.recent.len() >= RECENT_CAPACITY {
            inner.recent.pop_front();
        }
        inner.recent.push_back(entry.clone());
        if inner.per_topic.len() >= TOPIC_CAPACITY && !inner.per_topic.contains_key(&entry.topic) {
            // Évince le topic le plus ancien.
            if let Some(oldest) = inner
                .per_topic
                .values()
                .min_by_key(|e| e.received_at)
                .map(|e| e.topic.clone())
            {
                inner.per_topic.remove(&oldest);
            }
        }
        inner.per_topic.insert(entry.topic.clone(), entry);
    }

    pub fn snapshot(&self, topic_filter: Option<&str>) -> DiagnosticsSnapshot {
        let inner = self.inner.lock().expect("verrou diagnostic");
        let keep = |e: &&DiagnosticEntry| topic_filter.is_none_or(|f| e.topic.contains(f));
        let mut recent: Vec<DiagnosticEntry> = inner.recent.iter().rev().filter(keep).cloned().collect();
        recent.truncate(200);
        let mut topics: Vec<DiagnosticEntry> = inner.per_topic.values().filter(keep).cloned().collect();
        topics.sort_by(|a, b| a.topic.cmp(&b.topic));
        DiagnosticsSnapshot {
            recent,
            topics,
            total_recorded: inner.next_id,
        }
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().expect("verrou diagnostic");
        inner.recent.clear();
        inner.per_topic.clear();
    }
}

fn preview_payload(payload: &[u8], kind: PayloadKind) -> (String, bool) {
    match kind {
        PayloadKind::Empty => (String::new(), false),
        PayloadKind::Binary => {
            let hex = crate::crypto::to_hex(&payload[..payload.len().min(64)]);
            (format!("0x{hex}"), payload.len() > 64)
        }
        PayloadKind::Json => {
            let text = match serde_json::from_slice::<Value>(payload) {
                Ok(mut json) => {
                    mask_sensitive(&mut json);
                    json.to_string()
                }
                Err(_) => String::from_utf8_lossy(payload).into_owned(),
            };
            truncate(text)
        }
        PayloadKind::Number | PayloadKind::Text => truncate(String::from_utf8_lossy(payload).trim().to_string()),
    }
}

fn truncate(text: String) -> (String, bool) {
    if text.chars().count() > PREVIEW_MAX_CHARS {
        (text.chars().take(PREVIEW_MAX_CHARS).collect(), true)
    } else {
        (text, false)
    }
}

const SENSITIVE_KEYS: &[&str] = &[
    "password", "passwd", "pwd", "pass", "secret", "token", "apikey", "api_key", "auth", "key",
];

pub fn mask_sensitive(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                let lower = key.to_lowercase();
                if SENSITIVE_KEYS
                    .iter()
                    .any(|s| lower == *s || lower.ends_with(&format!("_{s}")) || lower.contains("password"))
                {
                    *child = Value::String("***".into());
                } else {
                    mask_sensitive(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(mask_sensitive),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg<'a>(topic: &'a str, payload: &'a [u8]) -> RawMessage<'a> {
        RawMessage {
            topic,
            payload,
            retained: false,
            qos: 0,
            received_at: Utc::now(),
        }
    }

    #[test]
    fn masks_sensitive_values() {
        let mut v = json!({"temperature": 21, "password": "x", "wifi": {"sta_password": "y", "ssid": "maison"}, "api_key": "z"});
        mask_sensitive(&mut v);
        assert_eq!(v["password"], "***");
        assert_eq!(v["wifi"]["sta_password"], "***");
        assert_eq!(v["wifi"]["ssid"], "maison");
        assert_eq!(v["api_key"], "***");
        assert_eq!(v["temperature"], 21);
    }

    #[test]
    fn records_recent_and_per_topic() {
        let d = Diagnostics::default();
        d.record(msg("a/b", b"21.5"), vec![]);
        d.record(msg("a/b", b"22.0"), vec![]);
        d.record(msg("a/c", br#"{"tC":20.0,"token":"abc"}"#), vec![]);
        let snap = d.snapshot(None);
        assert_eq!(snap.recent.len(), 3);
        assert_eq!(snap.topics.len(), 2);
        assert_eq!(snap.recent[0].topic, "a/c", "le plus récent en premier");
        assert!(!snap.recent[0].payload_preview.contains("abc"));
        assert_eq!(snap.recent[0].suggestions.len(), 1);
        let filtered = d.snapshot(Some("a/b"));
        assert_eq!(filtered.topics.len(), 1);
        assert_eq!(filtered.topics[0].payload_preview, "22.0");
    }

    #[test]
    fn ring_buffer_is_bounded() {
        let d = Diagnostics::default();
        for i in 0..(RECENT_CAPACITY + 10) {
            d.record(msg("t", i.to_string().as_bytes()), vec![]);
        }
        let inner = d.inner.lock().unwrap();
        assert_eq!(inner.recent.len(), RECENT_CAPACITY);
    }
}
