//! Écriture asynchrone des mesures par lots.
//!
//! Stratégie de reprise :
//! - erreur temporaire (réseau, base indisponible) : le lot reste en mémoire
//!   et est réessayé avec un délai progressif (1 s → 30 s) ;
//! - le tampon est borné à `MAX_BUFFER` mesures : au-delà, les plus anciennes
//!   sont abandonnées et comptées (`dropped`) ;
//! - erreur définitive (donnée refusée) : le lot est abandonné et signalé.
//!
//! Les compteurs sont exposés dans la page Santé : une mesure n'est jamais
//! présentée comme enregistrée tant que l'insertion n'a pas réussi.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{describe_db_error, is_transient};
use crate::{
    events::{Category, EventSink},
    mqtt::backoff::Backoff,
};

pub const QUEUE_CAPACITY: usize = 5_000;
pub const MAX_BUFFER: usize = 20_000;
const BATCH_SIZE: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementRow {
    pub device_id: Uuid,
    pub kind: String,
    pub ts: DateTime<Utc>,
    pub value: f64,
    pub unit: String,
    pub binding_id: Option<Uuid>,
    pub received_at: DateTime<Utc>,
}

#[derive(Default)]
pub struct PersistStats {
    enqueued: AtomicU64,
    persisted: AtomicU64,
    dropped: AtomicU64,
    failed_batches: AtomicU64,
    consecutive_failures: AtomicU32,
    pending: AtomicUsize,
    last_error: Mutex<Option<(DateTime<Utc>, String)>>,
    last_success_at: Mutex<Option<DateTime<Utc>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PersistStatsView {
    pub enqueued: u64,
    pub persisted: u64,
    pub dropped: u64,
    pub failed_batches: u64,
    pub consecutive_failures: u32,
    pub pending: usize,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub healthy: bool,
}

impl PersistStats {
    pub fn view(&self) -> PersistStatsView {
        let last_error = self.last_error.lock().expect("verrou stats").clone();
        let consecutive_failures = self.consecutive_failures.load(Ordering::Relaxed);
        PersistStatsView {
            enqueued: self.enqueued.load(Ordering::Relaxed),
            persisted: self.persisted.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            failed_batches: self.failed_batches.load(Ordering::Relaxed),
            consecutive_failures,
            pending: self.pending.load(Ordering::Relaxed),
            last_error_at: last_error.as_ref().map(|(t, _)| *t),
            last_error: last_error.map(|(_, e)| e),
            last_success_at: *self.last_success_at.lock().expect("verrou stats"),
            healthy: consecutive_failures == 0,
        }
    }
}

#[derive(Clone)]
pub struct Persister {
    tx: mpsc::Sender<MeasurementRow>,
    stats: Arc<PersistStats>,
}

impl Persister {
    pub fn new() -> (Self, mpsc::Receiver<MeasurementRow>) {
        let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
        (
            Self {
                tx,
                stats: Arc::new(PersistStats::default()),
            },
            rx,
        )
    }

    /// Met une mesure en file ; renvoie `false` si la file est pleine.
    pub fn enqueue(&self, row: MeasurementRow) -> bool {
        match self.tx.try_send(row) {
            Ok(()) => {
                self.stats.enqueued.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(_) => {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn stats(&self) -> PersistStatsView {
        self.stats.view()
    }

    pub fn stats_handle(&self) -> Arc<PersistStats> {
        self.stats.clone()
    }
}

pub async fn run_persister(
    db: PgPool,
    mut rx: mpsc::Receiver<MeasurementRow>,
    stats: Arc<PersistStats>,
    events: EventSink,
    shutdown: CancellationToken,
) {
    let mut buffer: VecDeque<MeasurementRow> = VecDeque::new();
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
    'outer: loop {
        if buffer.is_empty() {
            tokio::select! {
                maybe = rx.recv() => match maybe {
                    Some(row) => buffer.push_back(row),
                    None => break 'outer,
                },
                _ = shutdown.cancelled() => break 'outer,
            }
        }
        while let Ok(row) = rx.try_recv() {
            buffer.push_back(row);
        }
        enforce_capacity(&mut buffer, &stats);
        stats.pending.store(buffer.len(), Ordering::Relaxed);

        while !buffer.is_empty() {
            let n = buffer.len().min(BATCH_SIZE);
            let batch: Vec<MeasurementRow> = buffer.iter().take(n).cloned().collect();
            match insert_measurements(&db, &batch).await {
                Ok(_) => {
                    buffer.drain(..n);
                    stats.persisted.fetch_add(n as u64, Ordering::Relaxed);
                    *stats.last_success_at.lock().expect("verrou stats") = Some(Utc::now());
                    if stats.consecutive_failures.swap(0, Ordering::Relaxed) > 0 {
                        events.info(Category::Storage, "persistence", "Enregistrement des mesures rétabli");
                    }
                    backoff.reset();
                }
                Err(err) => {
                    let message = describe_db_error(&err);
                    stats.failed_batches.fetch_add(1, Ordering::Relaxed);
                    *stats.last_error.lock().expect("verrou stats") = Some((Utc::now(), message.clone()));
                    if !is_transient(&err) {
                        buffer.drain(..n);
                        stats.dropped.fetch_add(n as u64, Ordering::Relaxed);
                        events.error(
                            Category::Storage,
                            "persistence",
                            format!("{n} mesure(s) refusée(s) par la base : {message}"),
                        );
                        continue;
                    }
                    let failures = stats.consecutive_failures.fetch_add(1, Ordering::Relaxed) + 1;
                    if failures == 1 || failures % 20 == 0 {
                        events.error(
                            Category::Storage,
                            "persistence",
                            format!("Échec d'enregistrement des mesures ({} en attente) : {message} — nouvel essai automatique", buffer.len()),
                        );
                    }
                    let delay = backoff.next_delay();
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = shutdown.cancelled() => break 'outer,
                    }
                    break;
                }
            }
            stats.pending.store(buffer.len(), Ordering::Relaxed);
        }
        stats.pending.store(buffer.len(), Ordering::Relaxed);
    }

    // Arrêt gracieux : dernière tentative d'écriture.
    while let Ok(row) = rx.try_recv() {
        buffer.push_back(row);
    }
    if !buffer.is_empty() {
        let rows: Vec<MeasurementRow> = buffer.into_iter().collect();
        for chunk in rows.chunks(BATCH_SIZE) {
            match insert_measurements(&db, chunk).await {
                Ok(_) => {
                    stats.persisted.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                }
                Err(err) => {
                    stats.dropped.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    tracing::error!(erreur = %describe_db_error(&err), perdues = chunk.len(), "mesures non enregistrées à l'arrêt");
                }
            }
        }
    }
}

fn enforce_capacity(buffer: &mut VecDeque<MeasurementRow>, stats: &PersistStats) {
    if buffer.len() > MAX_BUFFER {
        let excess = buffer.len() - MAX_BUFFER;
        buffer.drain(..excess);
        stats.dropped.fetch_add(excess as u64, Ordering::Relaxed);
        tracing::error!(
            perdues = excess,
            "tampon de mesures plein : mesures les plus anciennes abandonnées"
        );
    }
}

/// Insertion d'un lot ; les doublons (même équipement, type et horodatage)
/// et les mesures d'équipements supprimés entre-temps sont ignorés.
pub async fn insert_measurements(db: &PgPool, rows: &[MeasurementRow]) -> Result<u64, sqlx::Error> {
    if rows.is_empty() {
        return Ok(0);
    }
    let device_ids: Vec<Uuid> = rows.iter().map(|r| r.device_id).collect();
    let kinds: Vec<String> = rows.iter().map(|r| r.kind.clone()).collect();
    let ts: Vec<DateTime<Utc>> = rows.iter().map(|r| r.ts).collect();
    let values: Vec<f64> = rows.iter().map(|r| r.value).collect();
    let units: Vec<String> = rows.iter().map(|r| r.unit.clone()).collect();
    let bindings: Vec<Option<Uuid>> = rows.iter().map(|r| r.binding_id).collect();
    let received: Vec<DateTime<Utc>> = rows.iter().map(|r| r.received_at).collect();
    let result = sqlx::query(
        "INSERT INTO measurements (device_id, kind, ts, value, unit, binding_id, received_at)
         SELECT t.device_id, t.kind, t.ts, t.value, t.unit, t.binding_id, t.received_at
         FROM UNNEST($1::uuid[], $2::text[], $3::timestamptz[], $4::float8[], $5::text[], $6::uuid[], $7::timestamptz[])
              AS t(device_id, kind, ts, value, unit, binding_id, received_at)
         WHERE EXISTS (SELECT 1 FROM devices d WHERE d.id = t.device_id)
         ON CONFLICT (device_id, kind, ts) DO NOTHING",
    )
    .bind(device_ids)
    .bind(kinds)
    .bind(ts)
    .bind(values)
    .bind(units)
    .bind(bindings)
    .bind(received)
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> MeasurementRow {
        MeasurementRow {
            device_id: Uuid::new_v4(),
            kind: "temperature".into(),
            ts: Utc::now(),
            value: 20.0,
            unit: "°C".into(),
            binding_id: None,
            received_at: Utc::now(),
        }
    }

    #[test]
    fn full_queue_counts_drops() {
        let (persister, _rx) = Persister::new();
        for _ in 0..QUEUE_CAPACITY {
            assert!(persister.enqueue(row()));
        }
        assert!(!persister.enqueue(row()));
        let stats = persister.stats();
        assert_eq!(stats.enqueued, QUEUE_CAPACITY as u64);
        assert_eq!(stats.dropped, 1);
    }

    #[test]
    fn buffer_capacity_drops_oldest() {
        let stats = PersistStats::default();
        let mut buffer: VecDeque<MeasurementRow> = (0..MAX_BUFFER + 5).map(|_| row()).collect();
        let fifth = buffer[5].clone();
        enforce_capacity(&mut buffer, &stats);
        assert_eq!(buffer.len(), MAX_BUFFER);
        assert_eq!(buffer[0], fifth);
        assert_eq!(stats.view().dropped, 5);
    }
}
