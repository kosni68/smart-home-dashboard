//! Accès PostgreSQL : connexion, migrations, utilitaires.

pub mod history;
pub mod persister;
pub mod retention;

use std::time::{Duration, Instant};

use anyhow::Context;
use sqlx::{PgPool, postgres::PgPoolOptions};

use crate::config::Secret;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Connexion avec nouvelles tentatives (PostgreSQL peut démarrer après le backend).
pub async fn connect(url: &Secret, max_connections: u32) -> anyhow::Result<PgPool> {
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let result = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url.expose())
            .await;
        match result {
            Ok(pool) => return Ok(pool),
            Err(err) if attempt < 30 => {
                tracing::warn!(tentative = attempt, erreur = %describe_db_error(&err), "base de données indisponible, nouvel essai dans 2 s");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(err) => {
                return Err(anyhow::anyhow!(describe_db_error(&err))).context("connexion à PostgreSQL impossible");
            }
        }
    }
}

/// Vérifie la disponibilité de la base et mesure la latence.
pub async fn ping(db: &PgPool) -> Result<Duration, String> {
    let start = Instant::now();
    match tokio::time::timeout(Duration::from_secs(3), sqlx::query("SELECT 1").execute(db)).await {
        Ok(Ok(_)) => Ok(start.elapsed()),
        Ok(Err(err)) => Err(describe_db_error(&err)),
        Err(_) => Err("délai de réponse de la base dépassé".into()),
    }
}

/// Message d'erreur SQL lisible et sans information sensible (pas d'URL de connexion).
pub fn describe_db_error(err: &sqlx::Error) -> String {
    match err {
        sqlx::Error::Database(db) => format!("erreur PostgreSQL {} : {}", db.code().unwrap_or_default(), db.message()),
        sqlx::Error::Io(io) => format!("erreur réseau vers PostgreSQL : {io}"),
        sqlx::Error::PoolTimedOut => "aucune connexion disponible (délai dépassé)".into(),
        sqlx::Error::PoolClosed => "pool de connexions fermé".into(),
        sqlx::Error::Configuration(_) => "configuration de connexion invalide (DATABASE_URL)".into(),
        sqlx::Error::Tls(_) => "erreur TLS vers PostgreSQL".into(),
        sqlx::Error::Protocol(p) => format!("erreur de protocole PostgreSQL : {p}"),
        other => format!(
            "erreur base de données : {}",
            other.to_string().chars().take(200).collect::<String>()
        ),
    }
}

/// Erreur temporaire (réessayable) ou définitive.
pub fn is_transient(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::Protocol(_) => true,
        sqlx::Error::Database(db) => db.code().is_some_and(|c| {
            c.starts_with("08") || c.starts_with("53") || c.starts_with("57P") || c == "40001" || c == "40P01"
        }),
        _ => false,
    }
}
