//! Smart Home Dashboard — backend Rust.
//!
//! Le binaire (`main.rs`) se contente de charger la configuration et d'appeler
//! [`app::run`]. Tous les modules sont exposés ici afin de pouvoir être testés
//! depuis `tests/`.

pub mod alerts;
pub mod allergies;
pub mod api;
pub mod app;
pub mod auth;
pub mod automation;
pub mod babyphone;
pub mod cameras;
pub mod comfort;
pub mod config;
pub mod config_transfer;
pub mod crypto;
pub mod devices;
pub mod display_devices;
pub mod energy;
pub mod error;
pub mod events;
pub mod floor_plans;
pub mod house;
pub mod hub;
pub mod location;
pub mod matter;
pub mod mqtt;
pub mod netguard;
pub mod netscan;
pub mod pollen;
pub mod push;
pub mod rooms;
pub mod seed;
pub mod sensors;
pub mod settings;
pub mod state;
pub mod storage;
pub mod sun;
pub mod totp;
pub mod weather;
pub mod webpush;

/// Version de l'application, injectée à la compilation.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
