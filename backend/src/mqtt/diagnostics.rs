//! Mémoire tampon des derniers messages MQTT reçus (explorateur MQTT).
//! Conservée en mémoire uniquement ; les valeurs de clés sensibles
//! (password, token, secret...) sont masquées.
//!
//! Pour chaque topic : dernier message avec son interprétation, nombre de
//! messages et court historique (borné en nombre et en taille). Une
//! révision croissante permet au navigateur de ne recharger que les topics
//! modifiés. Pendant l'exploration, tous les topics (`#`, `$SYS/#`) sont
//! souscrits ([`Diagnostics::keep_listening`]).

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, RwLock},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::sensors::decoder::{DecodedValue, FieldSuggestion, PayloadKind, TsSource, classify_payload, suggest_fields};

const RECENT_CAPACITY: usize = 300;
const TOPIC_CAPACITY: usize = 2000;
const PREVIEW_MAX_CHARS: usize = 2048;
/// Historique d'un topic : 20 messages au plus, 8 Ko d'aperçus au-delà des
/// deux derniers (comparaison avec le message précédent).
const HISTORY_PER_TOPIC: usize = 20;
const HISTORY_TOPIC_BYTES: usize = 8 * 1024;
/// Début du payload affiché dans l'arbre des topics.
const SUMMARY_PREVIEW_CHARS: usize = 120;
/// Écoute de tous les topics : prolongée par l'explorateur tant qu'il est ouvert.
pub const LISTEN_LEASE: Duration = Duration::from_secs(30);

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

/// Message de l'historique d'un topic (sans interprétation).
#[derive(Debug, Clone, Serialize)]
pub struct MessageSample {
    pub id: u64,
    pub received_at: DateTime<Utc>,
    pub retained: bool,
    pub qos: u8,
    pub payload_kind: PayloadKind,
    pub payload_size: usize,
    pub payload_preview: String,
    pub truncated: bool,
}

/// Topic de l'arbre de l'explorateur.
#[derive(Debug, Clone, Serialize)]
pub struct TopicSummary {
    pub topic: String,
    /// Révision de la dernière mise à jour.
    pub rev: u64,
    pub first_seen: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub message_count: u64,
    pub retained: bool,
    pub payload_kind: PayloadKind,
    pub payload_size: usize,
    /// Début du dernier payload.
    pub preview: String,
    /// Le topic alimente au moins un équipement.
    pub bound: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplorerSnapshot {
    pub rev: u64,
    /// `true` : liste complète à substituer ; sinon, seuls les topics
    /// modifiés depuis la révision demandée.
    pub full: bool,
    pub total_recorded: u64,
    pub topics: Vec<TopicSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopicDetail {
    pub topic: String,
    pub first_seen: DateTime<Utc>,
    pub message_count: u64,
    pub last: DiagnosticEntry,
    /// Messages conservés, du plus récent (le dernier) au plus ancien.
    pub history: Vec<MessageSample>,
}

struct TopicRecord {
    rev: u64,
    first_seen: DateTime<Utc>,
    count: u64,
    last: DiagnosticEntry,
    history: VecDeque<MessageSample>,
    history_bytes: usize,
}

impl TopicRecord {
    fn new(entry: DiagnosticEntry, rev: u64) -> Self {
        let first = sample(&entry);
        Self {
            rev,
            first_seen: entry.received_at,
            count: 1,
            history_bytes: first.payload_preview.len(),
            history: VecDeque::from([first]),
            last: entry,
        }
    }

    fn push(&mut self, entry: DiagnosticEntry, rev: u64) {
        self.rev = rev;
        self.count += 1;
        self.history_bytes += entry.payload_preview.len();
        self.history.push_back(sample(&entry));
        while self.history.len() > HISTORY_PER_TOPIC
            || (self.history_bytes > HISTORY_TOPIC_BYTES && self.history.len() > 2)
        {
            if let Some(old) = self.history.pop_front() {
                self.history_bytes -= old.payload_preview.len();
            }
        }
        self.last = entry;
    }

    fn summary(&self) -> TopicSummary {
        let last = &self.last;
        TopicSummary {
            topic: last.topic.clone(),
            rev: self.rev,
            first_seen: self.first_seen,
            received_at: last.received_at,
            message_count: self.count,
            retained: last.retained,
            payload_kind: last.payload_kind,
            payload_size: last.payload_size,
            preview: last.payload_preview.chars().take(SUMMARY_PREVIEW_CHARS).collect(),
            bound: !last.results.is_empty(),
        }
    }
}

fn sample(entry: &DiagnosticEntry) -> MessageSample {
    MessageSample {
        id: entry.id,
        received_at: entry.received_at,
        retained: entry.retained,
        qos: entry.qos,
        payload_kind: entry.payload_kind,
        payload_size: entry.payload_size,
        payload_preview: entry.payload_preview.clone(),
        truncated: entry.truncated,
    }
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    rev: u64,
    /// Dernière révision ayant retiré des topics (vidage, éviction) : un
    /// navigateur plus ancien doit recharger la liste complète.
    removed_rev: u64,
    recent: VecDeque<DiagnosticEntry>,
    per_topic: HashMap<String, TopicRecord>,
}

#[derive(Default)]
pub struct Diagnostics {
    inner: Mutex<Inner>,
    listen_until: RwLock<Option<DateTime<Utc>>>,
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
        inner.rev += 1;
        let rev = inner.rev;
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
        if let Some(record) = inner.per_topic.get_mut(&entry.topic) {
            record.push(entry, rev);
            return;
        }
        if inner.per_topic.len() >= TOPIC_CAPACITY {
            // Évince le topic le plus ancien.
            if let Some(oldest) = inner
                .per_topic
                .values()
                .min_by_key(|r| r.last.received_at)
                .map(|r| r.last.topic.clone())
            {
                inner.per_topic.remove(&oldest);
                inner.removed_rev = rev;
            }
        }
        inner
            .per_topic
            .insert(entry.topic.clone(), TopicRecord::new(entry, rev));
    }

    pub fn snapshot(&self, topic_filter: Option<&str>) -> DiagnosticsSnapshot {
        let inner = self.inner.lock().expect("verrou diagnostic");
        let keep = |e: &&DiagnosticEntry| topic_filter.is_none_or(|f| e.topic.contains(f));
        let mut recent: Vec<DiagnosticEntry> = inner.recent.iter().rev().filter(keep).cloned().collect();
        recent.truncate(200);
        let mut topics: Vec<DiagnosticEntry> = inner
            .per_topic
            .values()
            .map(|r| &r.last)
            .filter(keep)
            .cloned()
            .collect();
        topics.sort_by(|a, b| a.topic.cmp(&b.topic));
        DiagnosticsSnapshot {
            recent,
            topics,
            total_recorded: inner.next_id,
        }
    }

    /// Topics observés : tous, ou seulement ceux modifiés depuis `since`
    /// quand cette révision est encore exploitable.
    pub fn explorer(&self, since: Option<u64>) -> ExplorerSnapshot {
        let inner = self.inner.lock().expect("verrou diagnostic");
        // Révision future : le service a redémarré depuis.
        let full = since.is_none_or(|s| s < inner.removed_rev || s > inner.rev);
        let mut topics: Vec<TopicSummary> = inner
            .per_topic
            .values()
            .filter(|r| full || since.is_some_and(|s| r.rev > s))
            .map(TopicRecord::summary)
            .collect();
        topics.sort_by(|a, b| a.topic.cmp(&b.topic));
        ExplorerSnapshot {
            rev: inner.rev,
            full,
            total_recorded: inner.next_id,
            topics,
        }
    }

    pub fn topic(&self, topic: &str) -> Option<TopicDetail> {
        let inner = self.inner.lock().expect("verrou diagnostic");
        inner.per_topic.get(topic).map(|r| TopicDetail {
            topic: r.last.topic.clone(),
            first_seen: r.first_seen,
            message_count: r.count,
            last: r.last.clone(),
            history: r.history.iter().rev().cloned().collect(),
        })
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().expect("verrou diagnostic");
        inner.recent.clear();
        inner.per_topic.clear();
        inner.rev += 1;
        inner.removed_rev = inner.rev;
    }

    /// Prolonge l'écoute de tous les topics ; renvoie sa fin et `true` si
    /// elle commence (abonnements à mettre à jour).
    pub fn keep_listening(&self) -> (DateTime<Utc>, bool) {
        let now = Utc::now();
        let ends_at = now + chrono::Duration::from_std(LISTEN_LEASE).unwrap_or_default();
        let mut until = self.listen_until.write().expect("verrou diagnostic");
        let started = until.is_none_or(|end| end <= now);
        *until = Some(ends_at);
        (ends_at, started)
    }

    /// Arrête l'écoute ; renvoie `true` si elle était active.
    pub fn stop_listening(&self) -> bool {
        let was_listening = self.listening();
        *self.listen_until.write().expect("verrou diagnostic") = None;
        was_listening
    }

    pub fn listening_until(&self) -> Option<DateTime<Utc>> {
        self.listen_until
            .read()
            .expect("verrou diagnostic")
            .filter(|end| *end > Utc::now())
    }

    pub fn listening(&self) -> bool {
        self.listening_until().is_some()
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

    #[test]
    fn explorer_sends_only_topics_changed_since_revision() {
        let d = Diagnostics::default();
        d.record(msg("maison/salon", b"21.5"), vec![]);
        d.record(msg("maison/cave", b"12.0"), vec![]);
        let first = d.explorer(None);
        assert!(first.full);
        assert_eq!(first.rev, 2);
        let names: Vec<&str> = first.topics.iter().map(|t| t.topic.as_str()).collect();
        assert_eq!(names, ["maison/cave", "maison/salon"], "triés par nom");

        let unchanged = d.explorer(Some(first.rev));
        assert!(!unchanged.full);
        assert!(unchanged.topics.is_empty());

        d.record(msg("maison/salon", b"21.7"), vec![]);
        let delta = d.explorer(Some(first.rev));
        assert!(!delta.full);
        assert_eq!(delta.topics.len(), 1);
        assert_eq!(delta.topics[0].topic, "maison/salon");
        assert_eq!(delta.topics[0].preview, "21.7");
        assert_eq!(delta.topics[0].message_count, 2);

        // Révision inconnue (redémarrage du service) : liste complète.
        assert!(d.explorer(Some(delta.rev + 10)).full);
    }

    #[test]
    fn clearing_forces_a_full_reload() {
        let d = Diagnostics::default();
        d.record(msg("a", b"1"), vec![]);
        let rev = d.explorer(None).rev;
        d.clear();
        let after = d.explorer(Some(rev));
        assert!(after.full, "les topics supprimés doivent disparaître du navigateur");
        assert!(after.topics.is_empty());
        assert!(!d.explorer(Some(after.rev)).full);
    }

    #[test]
    fn evicting_a_topic_forces_a_full_reload() {
        let d = Diagnostics::default();
        for i in 0..TOPIC_CAPACITY {
            d.record(msg(&format!("t/{i}"), b"1"), vec![]);
        }
        let rev = d.explorer(None).rev;
        d.record(msg("t/nouveau", b"1"), vec![]);
        let after = d.explorer(Some(rev));
        assert!(after.full);
        assert_eq!(after.topics.len(), TOPIC_CAPACITY);
        assert!(after.topics.iter().any(|t| t.topic == "t/nouveau"));
    }

    #[test]
    fn topic_history_is_bounded_in_count_and_size() {
        let d = Diagnostics::default();
        for i in 0..(HISTORY_PER_TOPIC + 5) {
            d.record(msg("compteur", i.to_string().as_bytes()), vec![]);
        }
        let detail = d.topic("compteur").unwrap();
        assert_eq!(detail.message_count, (HISTORY_PER_TOPIC + 5) as u64);
        assert_eq!(detail.history.len(), HISTORY_PER_TOPIC);
        assert_eq!(
            detail.history[0].payload_preview,
            (HISTORY_PER_TOPIC + 4).to_string(),
            "le plus récent en premier"
        );
        assert_eq!(detail.last.payload_preview, detail.history[0].payload_preview);

        let big = "x".repeat(PREVIEW_MAX_CHARS);
        for _ in 0..10 {
            d.record(msg("gros", big.as_bytes()), vec![]);
        }
        let detail = d.topic("gros").unwrap();
        assert!(detail.history.len() >= 2, "le message précédent reste comparable");
        assert!(detail.history.iter().map(|s| s.payload_preview.len()).sum::<usize>() <= HISTORY_TOPIC_BYTES);
        assert!(d.topic("absent").is_none());
    }

    #[test]
    fn summary_preview_is_short() {
        let d = Diagnostics::default();
        let long = "a".repeat(500);
        d.record(msg("texte", long.as_bytes()), vec![]);
        let summary = &d.explorer(None).topics[0];
        assert_eq!(summary.preview.chars().count(), SUMMARY_PREVIEW_CHARS);
        assert_eq!(summary.payload_size, 500);
        assert!(!summary.bound);
    }

    #[test]
    fn listening_lease_starts_once_and_stops() {
        let d = Diagnostics::default();
        assert!(!d.listening());
        let (end, started) = d.keep_listening();
        assert!(started);
        assert!(end > Utc::now());
        assert!(d.listening());
        let (_, started_again) = d.keep_listening();
        assert!(!started_again, "simple prolongation");
        assert!(d.stop_listening());
        assert!(!d.listening());
        assert!(!d.stop_listening());
    }
}
