//! Chiffrement des paramètres sensibles stockés en base (mots de passe MQTT,
//! identifiants RTSP) et génération de jetons aléatoires.
//!
//! Algorithme : ChaCha20-Poly1305 avec une clé dérivée (SHA-256) de
//! `APP_SECRET_KEY`. Le nom du secret est utilisé comme donnée associée, ce qui
//! empêche de déplacer un chiffré d'une clé à une autre.

use std::fmt;

use anyhow::{Context, anyhow, bail};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload, rand_core::RngCore},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgExecutor, PgPool};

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

/// Décodage Base64 standard (remplissage facultatif, espaces ignorés).
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let digits: Vec<u8> = input.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let digits = digits
        .strip_suffix(b"==")
        .or_else(|| digits.strip_suffix(b"="))
        .unwrap_or(&digits);
    if digits.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    for chunk in digits.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= value(*c)? << (18 - 6 * i);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

/// Dérivation de clé des fichiers protégés par une phrase de passe
/// (paramètres fixes, inscrits dans le fichier).
pub const PASSPHRASE_KDF: &str = "argon2id-v19-m19456-t2-p1";
pub const PASSPHRASE_MIN_CHARS: usize = 10;

/// Données chiffrées par une phrase de passe (export de la configuration).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sealed {
    pub kdf: String,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn passphrase_cipher(passphrase: &str, salt: &[u8]) -> anyhow::Result<ChaCha20Poly1305> {
    let params = Params::new(19_456, 2, 1, Some(32)).map_err(|e| anyhow!("paramètres Argon2 : {e}"))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow!("dérivation de la clé : {e}"))?;
    Ok(ChaCha20Poly1305::new(Key::from_slice(&key)))
}

/// Chiffre avec une clé dérivée (Argon2id) de la phrase de passe ; `context`
/// est lié au chiffré comme donnée associée.
pub fn seal_with_passphrase(passphrase: &str, context: &str, plaintext: &[u8]) -> anyhow::Result<Sealed> {
    let salt = random_bytes::<16>();
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = passphrase_cipher(passphrase, &salt)?
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: context.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("échec du chiffrement"))?;
    Ok(Sealed {
        kdf: PASSPHRASE_KDF.into(),
        salt: base64(&salt),
        nonce: base64(&nonce),
        ciphertext: base64(&ciphertext),
    })
}

/// Déchiffre des données scellées ; l'erreur est un message destiné à l'utilisateur.
pub fn open_with_passphrase(sealed: &Sealed, passphrase: &str, context: &str) -> Result<Vec<u8>, String> {
    if sealed.kdf != PASSPHRASE_KDF {
        return Err(format!("méthode de chiffrement inconnue : {}", sealed.kdf));
    }
    let (Some(salt), Some(nonce), Some(ciphertext)) = (
        base64_decode(&sealed.salt),
        base64_decode(&sealed.nonce),
        base64_decode(&sealed.ciphertext),
    ) else {
        return Err("données chiffrées illisibles".into());
    };
    if salt.len() < 16 || nonce.len() != 12 {
        return Err("données chiffrées illisibles".into());
    }
    passphrase_cipher(passphrase, &salt)
        .map_err(|e| e.to_string())?
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad: context.as_bytes(),
            },
        )
        .map_err(|_| "phrase de passe incorrecte ou fichier modifié".into())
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
pub async fn put_secret<'e>(
    db: impl PgExecutor<'e>,
    crypto: &SecretBox,
    key: &str,
    plaintext: &str,
) -> anyhow::Result<()> {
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

pub async fn delete_secret<'e>(db: impl PgExecutor<'e>, key: &str) -> anyhow::Result<()> {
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
    fn base64_roundtrip() {
        for input in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0, 255, 128, 7],
        ] {
            assert_eq!(base64_decode(&base64(input)).unwrap(), input);
        }
        assert_eq!(base64_decode("Zm9vYg").unwrap(), b"foob", "remplissage facultatif");
        assert_eq!(base64_decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert!(base64_decode("Zm9v!").is_none());
        assert!(base64_decode("Z").is_none());
    }

    #[test]
    fn passphrase_sealing_roundtrip() {
        let sealed = seal_with_passphrase("une phrase de passe", "config", b"secrets").unwrap();
        assert_eq!(
            open_with_passphrase(&sealed, "une phrase de passe", "config").unwrap(),
            b"secrets"
        );
        assert!(open_with_passphrase(&sealed, "une autre phrase", "config").is_err());
        assert!(open_with_passphrase(&sealed, "une phrase de passe", "autre").is_err());
        let tampered = Sealed {
            kdf: "argon2id-v19-m1-t1-p1".into(),
            ..sealed
        };
        assert!(open_with_passphrase(&tampered, "une phrase de passe", "config").is_err());
    }

    #[test]
    fn sha256_is_stable() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
