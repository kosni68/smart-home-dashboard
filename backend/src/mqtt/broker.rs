//! Broker MQTT intégré (service `mosquitto`), utilisé dans les modes
//! « Interne » et « Mixte » de Configuration › MQTT.
//!
//! Le backend écrit dans le volume partagé avec le conteneur Mosquitto
//! (`MQTT_BROKER_CONFIG_DIR`) :
//! - `passwd` : comptes au format de `mosquitto_passwd` (empreintes
//!   PBKDF2-SHA512) : celui du tableau de bord, au mot de passe généré, et
//!   ceux des modules, gérés depuis l'interface ;
//! - `bridge.conf` : pont vers le broker externe (mode « Mixte »).
//!
//! Le superviseur du conteneur (`deploy/mosquitto/start.sh`) applique les
//! changements ; sans `passwd` (mode « Externe »), Mosquitto reste arrêté.

use std::path::Path;

use anyhow::Context;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha512;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;

use crate::{
    config::Secret,
    crypto,
    settings::{MqttMode, MqttSettings},
    state::AppState,
};

/// Compte du tableau de bord sur le broker intégré.
pub const DASHBOARD_USERNAME: &str = "smart-home-dashboard";
/// Mot de passe de ce compte, généré au premier usage et chiffré en base.
pub const PASSWORD_SECRET_KEY: &str = "mqtt.broker_password";
/// Port du broker sur le réseau Docker.
pub const INTERNAL_PORT: u16 = 1883;
/// Itérations PBKDF2, comme `mosquitto_passwd` 2.1.
const HASH_ITERATIONS: u32 = 1000;
const PASSWD_FILE: &str = "passwd";
const BRIDGE_FILE: &str = "bridge.conf";

/// Une seule écriture à la fois (service MQTT et routes des comptes), et un
/// seul mot de passe généré pour le tableau de bord.
static LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BrokerAccount {
    pub username: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Mot de passe du tableau de bord sur le broker intégré (créé au premier appel).
pub async fn dashboard_password(state: &AppState) -> anyhow::Result<Secret> {
    let _guard = LOCK.lock().await;
    stored_or_new_password(state).await
}

async fn stored_or_new_password(state: &AppState) -> anyhow::Result<Secret> {
    if let Some(password) = crypto::get_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY).await? {
        return Ok(Secret::new(password));
    }
    let password = crypto::random_token();
    crypto::put_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY, &password).await?;
    Ok(Secret::new(password))
}

/// Identifiant du pont sur le broker externe ; nomme aussi le topic de son état.
pub fn bridge_client_id(settings: &MqttSettings) -> String {
    format!("{}-bridge", settings.client_id)
}

/// État du pont publié par Mosquitto sur le broker intégré (`1` ou `0`).
pub fn bridge_state_topic(settings: &MqttSettings) -> String {
    format!("$SYS/broker/connection/{}/state", bridge_client_id(settings))
}

pub fn validate_username(username: &str) -> Result<(), String> {
    if username == DASHBOARD_USERNAME {
        return Err("nom réservé au compte du tableau de bord".into());
    }
    let valid = (1..=64).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if valid {
        Ok(())
    } else {
        Err("1 à 64 caractères parmi lettres, chiffres, point, - et _".into())
    }
}

pub fn validate_password(password: &str) -> Result<(), String> {
    if !(8..=256).contains(&password.chars().count()) {
        return Err("8 à 256 caractères".into());
    }
    if password.chars().any(char::is_control) {
        return Err("caractères de contrôle interdits".into());
    }
    Ok(())
}

pub async fn list_accounts(db: &PgPool) -> anyhow::Result<Vec<BrokerAccount>> {
    Ok(
        sqlx::query_as("SELECT username, created_at, updated_at FROM mqtt_broker_accounts ORDER BY username")
            .fetch_all(db)
            .await?,
    )
}

/// Crée le compte, ou remplace son mot de passe.
pub async fn put_account(db: &PgPool, username: &str, password: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO mqtt_broker_accounts (username, password_hash) VALUES ($1, $2)
         ON CONFLICT (username) DO UPDATE SET password_hash = EXCLUDED.password_hash, updated_at = now()",
    )
    .bind(username)
    .bind(hash_password(password))
    .execute(db)
    .await?;
    Ok(())
}

/// Supprime le compte ; `false` s'il n'existait pas.
pub async fn delete_account(db: &PgPool, username: &str) -> anyhow::Result<bool> {
    let result = sqlx::query("DELETE FROM mqtt_broker_accounts WHERE username = $1")
        .bind(username)
        .execute(db)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Écrit les fichiers lus par le conteneur Mosquitto selon le mode choisi.
/// Sans volume partagé (hors Docker), ne fait rien.
pub async fn sync(state: &AppState) -> anyhow::Result<()> {
    let Some(dir) = state.config.mqtt.broker_config_dir.as_deref() else {
        return Ok(());
    };
    let _guard = LOCK.lock().await;
    let settings = state.settings.get().mqtt;
    if settings.mode == MqttMode::External {
        remove(&dir.join(BRIDGE_FILE)).await?;
        return remove(&dir.join(PASSWD_FILE)).await;
    }

    // Pont écrit avant les comptes, dont l'apparition démarre le broker :
    // il démarre directement avec son pont.
    if settings.mode == MqttMode::Mixed {
        let (password, _) = super::external_password(state).await;
        let config = bridge_config(&settings, password.as_ref().map(Secret::expose))?;
        write(&dir.join(BRIDGE_FILE), &config).await?;
    } else {
        remove(&dir.join(BRIDGE_FILE)).await?;
    }

    let mut passwd = format!(
        "{DASHBOARD_USERNAME}:{}\n",
        hash_password(stored_or_new_password(state).await?.expose())
    );
    let accounts: Vec<(String, String)> =
        sqlx::query_as("SELECT username, password_hash FROM mqtt_broker_accounts ORDER BY username")
            .fetch_all(&state.db)
            .await?;
    for (username, hash) in accounts {
        passwd.push_str(&format!("{username}:{hash}\n"));
    }
    write(&dir.join(PASSWD_FILE), &passwd).await
}

/// Pont vers le broker externe : tous les topics, dans les deux sens.
fn bridge_config(settings: &MqttSettings, password: Option<&str>) -> anyhow::Result<String> {
    let mut lines = vec![
        "# Généré par le tableau de bord (Configuration › MQTT, mode « Mixte »).".to_string(),
        "connection externe".into(),
        format!("address {}:{}", settings.host, settings.port),
        format!("remote_clientid {}", bridge_client_id(settings)),
        "topic # both 1".into(),
        // État du pont publié sur le broker intégré seulement.
        "notifications true".into(),
        "notifications_local_only true".into(),
    ];
    if let Some(username) = settings.username.as_deref().filter(|u| !u.is_empty()) {
        lines.push(format!("remote_username {username}"));
        if let Some(password) = password {
            lines.push(format!("remote_password {password}"));
        }
    }
    // Un saut de ligne injecterait une directive dans la configuration.
    anyhow::ensure!(
        !lines.iter().any(|line| line.chars().any(char::is_control)),
        "caractère de contrôle dans l'hôte, l'utilisateur ou le mot de passe du broker externe"
    );
    Ok(lines.join("\n") + "\n")
}

/// Empreinte au format de `mosquitto_passwd` : `$7$<itérations>$<sel>$<empreinte>`
/// (PBKDF2-HMAC-SHA512, sel de 64 octets, Base64).
pub fn hash_password(password: &str) -> String {
    let salt = crypto::random_bytes::<64>();
    let hash = pbkdf2_sha512(password.as_bytes(), &salt, HASH_ITERATIONS);
    format!(
        "$7${HASH_ITERATIONS}${}${}",
        crypto::base64(&salt),
        crypto::base64(&hash)
    )
}

/// PBKDF2-HMAC-SHA512 réduit à un bloc : 64 octets, la taille retenue par Mosquitto.
fn pbkdf2_sha512(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 64] {
    let key = Hmac::<Sha512>::new_from_slice(password).expect("HMAC accepte toute taille de clé");
    let mut mac = key.clone();
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    let mut block = [0u8; 64];
    block.copy_from_slice(&mac.finalize().into_bytes());
    let mut out = block;
    for _ in 1..iterations {
        let mut mac = key.clone();
        mac.update(&block);
        block.copy_from_slice(&mac.finalize().into_bytes());
        out.iter_mut().zip(block).for_each(|(o, b)| *o ^= b);
    }
    out
}

/// Écriture atomique (fichier temporaire renommé), lisible par le groupe :
/// le conteneur Mosquitto en fait partie.
async fn write(path: &Path, content: &str) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let tmp = path.with_extension("tmp");
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o640);
    let mut file = options
        .open(&tmp)
        .await
        .with_context(|| format!("écriture de {}", tmp.display()))?;
    file.write_all(content.as_bytes()).await?;
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&tmp, path)
        .await
        .with_context(|| format!("écriture de {}", path.display()))
}

async fn remove(path: &Path) -> anyhow::Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("suppression de {}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(field: &str) -> Vec<u8> {
        crypto::base64_decode(field).unwrap()
    }

    #[test]
    fn hashes_match_mosquitto_passwd() {
        // Produit par `mosquitto_passwd` 2.1.2 pour le mot de passe « mot ».
        let reference = "$7$1000$DtrO2k4AySRpLe6OkQuJJcVTZOWQ8A8ZGcDrTRZxpqcgZ53hHntrEiliVgrWUxKlv70wagOblD7D6AavqKLxMg==$tPipCPA3QtObE2KdQXZnPJTHlf7DJ1jRDHggRSlA2AQ3Khh910xRXtSpwvS4CkAJOKdr71pgLl64QqRs2IA+EA==";
        let fields: Vec<&str> = reference.split('$').collect();
        let salt = decode(fields[3]);
        assert_eq!(pbkdf2_sha512(b"mot", &salt, 1000).to_vec(), decode(fields[4]));
        assert_ne!(pbkdf2_sha512(b"mot2", &salt, 1000).to_vec(), decode(fields[4]));
    }

    #[test]
    fn generated_hashes_use_the_mosquitto_format() {
        let hash = hash_password("mot de:passe");
        let fields: Vec<&str> = hash.split('$').collect();
        assert_eq!(&fields[..3], ["", "7", "1000"]);
        let salt = decode(fields[3]);
        assert_eq!(salt.len(), 64);
        assert_eq!(pbkdf2_sha512(b"mot de:passe", &salt, 1000).to_vec(), decode(fields[4]));
        assert_ne!(hash, hash_password("mot de:passe"), "sel aléatoire");
    }

    #[test]
    fn bridge_relays_every_topic_with_the_external_credentials() {
        let settings = MqttSettings {
            mode: MqttMode::Mixed,
            host: "192.168.1.171".into(),
            username: Some("ha-mqtt".into()),
            ..MqttSettings::default()
        };
        let config = bridge_config(&settings, Some("mot de:passe #1")).unwrap();
        assert!(config.contains("\naddress 192.168.1.171:1883\n"), "{config}");
        assert!(config.contains("\nremote_clientid smart-home-dashboard-bridge\n"));
        assert!(config.contains("\ntopic # both 1\n"));
        assert!(config.contains("\nremote_username ha-mqtt\nremote_password mot de:passe #1\n"));
        assert_eq!(
            bridge_state_topic(&settings),
            "$SYS/broker/connection/smart-home-dashboard-bridge/state"
        );
    }

    #[test]
    fn bridge_rejects_injected_directives() {
        let settings = MqttSettings {
            host: "192.168.1.171".into(),
            username: Some("ha-mqtt".into()),
            ..MqttSettings::default()
        };
        assert!(bridge_config(&settings, Some("x\ntopic secret/# in 0")).is_err());
        let anonymous = MqttSettings {
            username: None,
            ..settings
        };
        let config = bridge_config(&anonymous, Some("ignoré")).unwrap();
        assert!(
            !config.contains("remote_username") && !config.contains("remote_password"),
            "{config}"
        );
    }

    #[test]
    fn account_names_are_restricted() {
        assert!(validate_username("shelly-salon_1.2").is_ok());
        assert!(validate_username(DASHBOARD_USERNAME).is_err());
        assert!(validate_username("").is_err());
        assert!(validate_username("a:b").is_err());
        assert!(validate_username("avec espace").is_err());
        assert!(validate_password("court").is_err());
        assert!(validate_password("assez long").is_ok());
        assert!(validate_password("saut de\nligne").is_err());
    }
}
