//! Chiffrement des paramètres sensibles stockés en base (mots de passe MQTT,
//! identifiants RTSP) et génération de jetons aléatoires.
//!
//! Algorithme : ChaCha20-Poly1305 avec une clé dérivée (SHA-256) de
//! `APP_SECRET_KEY`. Le nom du secret est utilisé comme donnée associée, ce qui
//! empêche de déplacer un chiffré d'une clé à une autre.

use std::fmt;

use anyhow::{Context, anyhow, bail};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload, rand_core::RngCore},
};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

#[derive(Clone)]
pub struct SecretBox {
    cipher: ChaCha20Poly1305,
}

impl fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBox(***)")
    }
}

impl SecretBox {
    pub fn new(master_key: &str) -> Self {
        let digest = Sha256::digest(master_key.as_bytes());
        Self {
            cipher: ChaCha20Poly1305::new(Key::from_slice(&digest)),
        }
    }

    pub fn encrypt(&self, context: &str, plaintext: &[u8]) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
        let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("échec du chiffrement"))?;
        Ok((nonce.to_vec(), ciphertext))
    }

    pub fn decrypt(&self, context: &str, nonce: &[u8], ciphertext: &[u8]) -> anyhow::Result<Vec<u8>> {
        if nonce.len() != 12 {
            bail!("nonce invalide");
        }
        self.cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("déchiffrement impossible (APP_SECRET_KEY modifiée ?)"))
    }
}

/// Jeton aléatoire de 256 bits encodé en hexadécimal.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    to_hex(&bytes)
}

/// Entier aléatoire (gigue des délais de reconnexion).
pub fn random_u32() -> u32 {
    OsRng.next_u32()
}

/// Octets aléatoires (nonces des protocoles d'authentification).
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

/// Encodage Base64 standard (avec remplissage).
pub fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn sha256_hex(input: &str) -> String {
    to_hex(&Sha256::digest(input.as_bytes()))
}

pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Enregistre (ou remplace) un secret chiffré.
pub async fn put_secret(db: &PgPool, crypto: &SecretBox, key: &str, plaintext: &str) -> anyhow::Result<()> {
    let (nonce, ciphertext) = crypto.encrypt(key, plaintext.as_bytes())?;
    sqlx::query(
        "INSERT INTO secrets (key, nonce, ciphertext, updated_at) VALUES ($1, $2, $3, now())
         ON CONFLICT (key) DO UPDATE SET nonce = EXCLUDED.nonce, ciphertext = EXCLUDED.ciphertext, updated_at = now()",
    )
    .bind(key)
    .bind(nonce)
    .bind(ciphertext)
    .execute(db)
    .await
    .context("enregistrement du secret")?;
    Ok(())
}

/// Lit et déchiffre un secret ; `None` s'il n'existe pas.
pub async fn get_secret(db: &PgPool, crypto: &SecretBox, key: &str) -> anyhow::Result<Option<String>> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as("SELECT nonce, ciphertext FROM secrets WHERE key = $1")
        .bind(key)
        .fetch_optional(db)
        .await
        .context("lecture du secret")?;
    match row {
        None => Ok(None),
        Some((nonce, ciphertext)) => {
            let plain = crypto.decrypt(key, &nonce, &ciphertext)?;
            Ok(Some(String::from_utf8(plain).context("secret non UTF-8")?))
        }
    }
}

pub async fn secret_exists(db: &PgPool, key: &str) -> anyhow::Result<bool> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM secrets WHERE key = $1)")
        .bind(key)
        .fetch_one(db)
        .await?;
    Ok(exists)
}

pub async fn delete_secret(db: &PgPool, key: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM secrets WHERE key = $1")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_then_decrypt_roundtrip() {
        let sb = SecretBox::new("une-cle-de-test-suffisamment-longue");
        let (nonce, ct) = sb.encrypt("mqtt.password", b"motdepasse").unwrap();
        assert_ne!(ct, b"motdepasse");
        assert_eq!(sb.decrypt("mqtt.password", &nonce, &ct).unwrap(), b"motdepasse");
    }

    #[test]
    fn ciphertext_is_bound_to_its_context() {
        let sb = SecretBox::new("une-cle-de-test-suffisamment-longue");
        let (nonce, ct) = sb.encrypt("camera:a", b"secret").unwrap();
        assert!(sb.decrypt("camera:b", &nonce, &ct).is_err());
    }

    #[test]
    fn wrong_master_key_fails() {
        let a = SecretBox::new("cle-numero-un-suffisamment-longue!");
        let b = SecretBox::new("cle-numero-deux-suffisamment-longue");
        let (nonce, ct) = a.encrypt("k", b"secret").unwrap();
        assert!(b.decrypt("k", &nonce, &ct).is_err());
    }

    #[test]
    fn tokens_are_unique_and_hex() {
        let t1 = random_token();
        let t2 = random_token();
        assert_eq!(t1.len(), 64);
        assert_ne!(t1, t2);
        assert!(t1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn sha256_is_stable() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
