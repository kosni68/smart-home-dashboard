//! Tests d'intégration : API HTTP, persistance PostgreSQL, permissions,
//! pipeline MQTT simulé. Nécessitent `DATABASE_URL` (une base de test est
//! créée par test via `sqlx::test`). Aucun équipement physique n'est contacté :
//! les commandes passent par `RecordingPublisher`.
//!
//! Une seule cible de test (`cargo test --test api`) : `common` réunit
//! l'application de test et les aides, un module par domaine.

mod common;

mod alerts;
mod automations;
mod babyphone;
mod cameras;
mod climate;
mod comfort;
mod config_transfer;
mod devices;
mod energy;
mod location;
mod matter;
mod mqtt;
mod security;
