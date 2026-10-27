//! Journal d'événements centralisé.
//!
//! [`EventSink::emit`] est non bloquant : l'événement est journalisé via
//! `tracing`, diffusé en temps réel puis placé dans une file bornée consommée
//! par [`run_event_writer`], qui l'insère en base par lots. Si la file est
//! pleine, l'événement est compté comme perdu (visible dans la page Santé).

use std::{
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::hub::Hub;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

impl FromStr for Severity {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            "critical" => Ok(Self::Critical),
            other => Err(format!("gravité inconnue : {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Mqtt,
    Sensor,
    Camera,
    Device,
    Automation,
    Alert,
    Storage,
    System,
    Security,
    Weather,
    Config,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mqtt => "mqtt",
            Self::Sensor => "sensor",
            Self::Camera => "camera",
            Self::Device => "device",
            Self::Automation => "automation",
            Self::Alert => "alert",
            Self::Storage => "storage",
            Self::System => "system",
            Self::Security => "security",
            Self::Weather => "weather",
            Self::Config => "config",
        }
    }

    pub const ALL: [Category; 11] = [
        Self::Mqtt,
        Self::Sensor,
        Self::Camera,
        Self::Device,
        Self::Automation,
        Self::Alert,
        Self::Storage,
        Self::System,
        Self::Security,
        Self::Weather,
        Self::Config,
    ];
}

impl FromStr for Category {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| format!("catégorie inconnue : {s}"))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NewEvent {
    pub ts: DateTime<Utc>,
    pub category: Category,
    pub severity: Severity,
    pub source: String,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub message: String,
    pub details: Option<Value>,
}

impl NewEvent {
    pub fn new(category: Category, severity: Severity, source: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ts: Utc::now(),
            category,
            severity,
            source: source.into(),
            device_id: None,
            camera_id: None,
            message: message.into(),
            details: None,
        }
    }

    pub fn device(mut self, id: Uuid) -> Self {
        self.device_id = Some(id);
        self
    }

    pub fn camera(mut self, id: Uuid) -> Self {
        self.camera_id = Some(id);
        self
    }

    pub fn details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct EventRecord {
    pub id: i64,
    pub ts: DateTime<Utc>,
    pub category: String,
    pub severity: String,
    pub source: String,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub message: String,
    pub details: Option<Value>,
}

#[derive(Clone)]
pub struct EventSink {
    tx: mpsc::Sender<NewEvent>,
    hub: Hub,
    dropped: Arc<AtomicU64>,
}

impl EventSink {
    pub fn new(hub: Hub, capacity: usize) -> (Self, mpsc::Receiver<NewEvent>) {
        let (tx, rx) = mpsc::channel(capacity);
        (
            Self {
                tx,
                hub,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    pub fn emit(&self, event: NewEvent) {
        match event.severity {
            Severity::Debug => {
                tracing::debug!(category = event.category.as_str(), source = %event.source, "{}", event.message)
            }
            Severity::Info => {
                tracing::info!(category = event.category.as_str(), source = %event.source, "{}", event.message)
            }
            Severity::Warning => {
                tracing::warn!(category = event.category.as_str(), source = %event.source, "{}", event.message)
            }
            Severity::Error | Severity::Critical => {
                tracing::error!(category = event.category.as_str(), source = %event.source, "{}", event.message)
            }
        }
        self.hub.publish("event", &event);
        if self.tx.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn info(&self, category: Category, source: &str, message: impl Into<String>) {
        self.emit(NewEvent::new(category, Severity::Info, source, message));
    }

    pub fn warn(&self, category: Category, source: &str, message: impl Into<String>) {
        self.emit(NewEvent::new(category, Severity::Warning, source, message));
    }

    pub fn error(&self, category: Category, source: &str, message: impl Into<String>) {
        self.emit(NewEvent::new(category, Severity::Error, source, message));
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Insère les événements par lots ; en cas d'erreur SQL, le lot est conservé
/// et réessayé (dans la limite d'un tampon de 5 000 événements).
pub async fn run_event_writer(db: PgPool, mut rx: mpsc::Receiver<NewEvent>, shutdown: CancellationToken) {
    const MAX_BUFFER: usize = 5_000;
    let mut buffer: Vec<NewEvent> = Vec::new();
    loop {
        tokio::select! {
            maybe = rx.recv() => match maybe {
                Some(ev) => buffer.push(ev),
                None => break,
            },
            _ = shutdown.cancelled() => break,
        }
        // Regroupe ce qui est déjà disponible.
        while buffer.len() < 500 {
            match rx.try_recv() {
                Ok(ev) => buffer.push(ev),
                Err(_) => break,
            }
        }
        if let Err(err) = insert_events(&db, &buffer).await {
            tracing::warn!(error = %err, pending = buffer.len(), "écriture du journal différée");
            if buffer.len() > MAX_BUFFER {
                let excess = buffer.len() - MAX_BUFFER;
                buffer.drain(..excess);
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = shutdown.cancelled() => break,
            }
        } else {
            buffer.clear();
        }
    }
    // Dernière tentative à l'arrêt.
    while let Ok(ev) = rx.try_recv() {
        buffer.push(ev);
    }
    if !buffer.is_empty() {
        let _ = insert_events(&db, &buffer).await;
    }
}

async fn insert_events(db: &PgPool, events: &[NewEvent]) -> Result<(), sqlx::Error> {
    if events.is_empty() {
        return Ok(());
    }
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        "INSERT INTO events (ts, category, severity, source, device_id, camera_id, message, details) ",
    );
    qb.push_values(events, |mut b, ev| {
        b.push_bind(ev.ts)
            .push_bind(ev.category.as_str())
            .push_bind(ev.severity.as_str())
            .push_bind(&ev.source)
            .push_bind(ev.device_id)
            .push_bind(ev.camera_id)
            .push_bind(&ev.message)
            .push_bind(&ev.details);
    });
    qb.build().execute(db).await?;
    Ok(())
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct EventFilter {
    pub category: Option<String>,
    pub min_severity: Option<String>,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub search: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub limit: i64,
    pub offset: i64,
    pub has_more: bool,
}

pub async fn list_events(db: &PgPool, filter: &EventFilter) -> Result<Page<EventRecord>, sqlx::Error> {
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let offset = filter.offset.unwrap_or(0).max(0);
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        "SELECT id, ts, category, severity, source, device_id, camera_id, message, details FROM events WHERE TRUE",
    );
    if let Some(category) = &filter.category {
        qb.push(" AND category = ").push_bind(category);
    }
    if let Some(min) = filter.min_severity.as_deref().and_then(|s| Severity::from_str(s).ok()) {
        let allowed: Vec<&str> = [
            Severity::Debug,
            Severity::Info,
            Severity::Warning,
            Severity::Error,
            Severity::Critical,
        ]
        .into_iter()
        .filter(|s| *s >= min)
        .map(Severity::as_str)
        .collect();
        qb.push(" AND severity = ANY(").push_bind(allowed).push(")");
    }
    if let Some(device_id) = filter.device_id {
        qb.push(" AND device_id = ").push_bind(device_id);
    }
    if let Some(camera_id) = filter.camera_id {
        qb.push(" AND camera_id = ").push_bind(camera_id);
    }
    if let Some(from) = filter.from {
        qb.push(" AND ts >= ").push_bind(from);
    }
    if let Some(to) = filter.to {
        qb.push(" AND ts < ").push_bind(to);
    }
    if let Some(search) = filter.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let escaped = search.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        qb.push(" AND message ILIKE ").push_bind(format!("%{escaped}%"));
    }
    qb.push(" ORDER BY ts DESC, id DESC LIMIT ")
        .push_bind(limit + 1)
        .push(" OFFSET ")
        .push_bind(offset);
    let mut items: Vec<EventRecord> = qb.build_query_as().fetch_all(db).await?;
    let has_more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    Ok(Page {
        items,
        limit,
        offset,
        has_more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_ordering_and_parsing() {
        assert!(Severity::Critical > Severity::Warning);
        assert_eq!("warning".parse::<Severity>().unwrap(), Severity::Warning);
        assert!("fatal".parse::<Severity>().is_err());
    }

    #[test]
    fn category_roundtrip() {
        for c in Category::ALL {
            assert_eq!(c.as_str().parse::<Category>().unwrap(), c);
        }
    }

    #[tokio::test]
    async fn full_queue_counts_dropped_events() {
        let (sink, _rx) = EventSink::new(Hub::new(4), 1);
        sink.info(Category::System, "test", "premier");
        sink.info(Category::System, "test", "second");
        assert_eq!(sink.dropped(), 1);
    }
}
