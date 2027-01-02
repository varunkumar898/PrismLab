//! Authenticated encryption (XChaCha20-Poly1305 default, AES-256-GCM optional),
//! Argon2id passphrase derivation, printable recovery keys, and key rotation envelopes.
//!
//! Uses only vetted RustCrypto crates — no hand-rolled cryptography.

use aes_gcm::{
    Aes256Gcm, Nonce as AesNonce,
    aead::{Aead, KeyInit},
};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Symmetric project key length in bytes (256-bit).
pub const KEY_LEN: usize = 32;
/// Salt length for Argon2id passphrase derivation.
pub const SALT_LEN: usize = 16;
/// Nonce length for XChaCha20-Poly1305 (192-bit random nonce).
pub const XCHACHA_NONCE_LEN: usize = 24;
/// Nonce length for AES-256-GCM (96-bit).
pub const AES_GCM_NONCE_LEN: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CipherKind {
    /// Default: fast on all CPUs, safe random 192-bit nonces.
    #[default]
    XChaCha20Poly1305,
    /// Uses hardware AES instructions on ARM64 and x86_64 where available.
    Aes256Gcm,
}

impl CipherKind {
    #[must_use]
    pub const fn nonce_len(self) -> usize {
        match self {
            Self::XChaCha20Poly1305 => XCHACHA_NONCE_LEN,
            Self::Aes256Gcm => AES_GCM_NONCE_LEN,
        }
    }
}

/// Zeroized 256-bit key material. Never implements `Display` or `Serialize`.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct KeyMaterial {
    bytes: [u8; KEY_LEN],
}

impl fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyMaterial([REDACTED])")
    }
}

impl KeyMaterial {
    #[must_use]
    pub fn generate() -> Self {
        let mut bytes = [0_u8; KEY_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self { bytes }
    }

    #[must_use]
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { bytes }
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.bytes
    }
}

/// Encrypted payload stored on disk or sent to a remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedBlob {
    pub cipher: CipherKind,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// Thin AEAD wrapper selecting XChaCha20-Poly1305 or AES-256-GCM.
#[derive(Clone)]
pub struct AeadCipher {
    kind: CipherKind,
    key: KeyMaterial,
}

impl fmt::Debug for AeadCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AeadCipher")
            .field("kind", &self.kind)
            .field("key", &"[REDACTED]")
            .finish()
    }
}

impl AeadCipher {
    #[must_use]
    pub fn new(kind: CipherKind, key: KeyMaterial) -> Self {
        Self { kind, key }
    }

    #[must_use]
    pub const fn kind(&self) -> CipherKind {
        self.kind
    }

    /// Encrypts `plaintext` with a fresh OS-random nonce. Returns an authenticated blob.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<EncryptedBlob, String> {
        match self.kind {
            CipherKind::XChaCha20Poly1305 => {
                let mut nonce = [0_u8; XCHACHA_NONCE_LEN];
                OsRng.fill_bytes(&mut nonce);
                let cipher = XChaCha20Poly1305::new(self.key.as_bytes().into());
                let ciphertext = cipher
                    .encrypt(XNonce::from_slice(&nonce), plaintext)
                    .map_err(|e| format!("encryption failed: {e}"))?;
                Ok(EncryptedBlob {
                    cipher: self.kind,
                    nonce: nonce.to_vec(),
                    ciphertext,
                })
            }
            CipherKind::Aes256Gcm => {
                let mut nonce = [0_u8; AES_GCM_NONCE_LEN];
                OsRng.fill_bytes(&mut nonce);
                let cipher = Aes256Gcm::new(self.key.as_bytes().into());
                let ciphertext = cipher
                    .encrypt(AesNonce::from_slice(&nonce), plaintext)
                    .map_err(|e| format!("encryption failed: {e}"))?;
                Ok(EncryptedBlob {
                    cipher: self.kind,
                    nonce: nonce.to_vec(),
                    ciphertext,
                })
            }
        }
    }

    /// Decrypts and authenticates `blob`. Fails cleanly on wrong key or any flipped bit.
    pub fn decrypt(&self, blob: &EncryptedBlob) -> Result<Vec<u8>, String> {
        if blob.nonce.len() != blob.cipher.nonce_len() {
            return Err("encrypted chunk has invalid nonce length".to_owned());
        }
        match blob.cipher {
            CipherKind::XChaCha20Poly1305 => {
                let cipher = XChaCha20Poly1305::new(self.key.as_bytes().into());
                cipher
                    .decrypt(XNonce::from_slice(&blob.nonce), blob.ciphertext.as_slice())
                    .map_err(|_| "cannot unlock data: wrong key or corrupted chunk".to_owned())
            }
            CipherKind::Aes256Gcm => {
                let cipher = Aes256Gcm::new(self.key.as_bytes().into());
                cipher
                    .decrypt(
                        AesNonce::from_slice(&blob.nonce),
                        blob.ciphertext.as_slice(),
                    )
                    .map_err(|_| "cannot unlock data: wrong key or corrupted chunk".to_owned())
            }
        }
    }
}

/// Derives a 256-bit key from a user passphrase using Argon2id.
pub fn derive_key_argon2id(passphrase: &str, salt: &[u8; SALT_LEN]) -> Result<KeyMaterial, String> {
    let params = Params::new(19_456, 2, 1, Some(KEY_LEN))
        .map_err(|e| format!("invalid Argon2id params: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0_u8; KEY_LEN];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| format!("key derivation failed: {e}"))?;
    Ok(KeyMaterial::from_bytes(out))
}

/// Formats a 256-bit recovery key as grouped uppercase hex for printing or saving.
#[must_use]
pub fn format_recovery_key(key: &KeyMaterial) -> String {
    let encoded = hex::encode_upper(key.as_bytes());
    encoded
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("-")
}

/// Parses a grouped recovery key back into `KeyMaterial`.
pub fn parse_recovery_key(text: &str) -> Result<KeyMaterial, String> {
    let clean: String = text
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\n'))
        .collect();
    let raw = hex::decode(&clean).map_err(|_| "recovery key format is invalid".to_owned())?;
    let bytes: [u8; KEY_LEN] = raw
        .try_into()
        .map_err(|_| "recovery key must be 32 bytes (64 hex chars)".to_owned())?;
    Ok(KeyMaterial::from_bytes(bytes))
}

/// Envelope storing a project data key wrapped under a passphrase-derived key.
/// Key rotation re-wraps the same data key under a new passphrase/salt without rewriting chunks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyEnvelope {
    pub version: u32,
    pub salt: [u8; SALT_LEN],
    pub wrapped_data_key: EncryptedBlob,
}

impl KeyEnvelope {
    pub fn wrap(
        data_key: &KeyMaterial,
        passphrase: &str,
        kind: CipherKind,
    ) -> Result<Self, String> {
        let mut salt = [0_u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        let kek = derive_key_argon2id(passphrase, &salt)?;
        let wrapper = AeadCipher::new(kind, kek);
        let wrapped_data_key = wrapper.encrypt(data_key.as_bytes())?;
        Ok(Self {
            version: 1,
            salt,
            wrapped_data_key,
        })
    }

    pub fn unwrap(&self, passphrase: &str) -> Result<KeyMaterial, String> {
        let kek = derive_key_argon2id(passphrase, &self.salt)?;
        let wrapper = AeadCipher::new(self.wrapped_data_key.cipher, kek);
        let mut raw = wrapper.decrypt(&self.wrapped_data_key)?;
        if raw.len() != KEY_LEN {
            raw.zeroize();
            return Err("unwrapped project key has unexpected length".to_owned());
        }
        let mut bytes = [0_u8; KEY_LEN];
        bytes.copy_from_slice(&raw);
        raw.zeroize();
        Ok(KeyMaterial::from_bytes(bytes))
    }

    /// Rotates the wrapping passphrase while keeping all encrypted media chunks readable.
    pub fn rotate_passphrase(
        &self,
        old_passphrase: &str,
        new_passphrase: &str,
    ) -> Result<Self, String> {
        let data_key = self.unwrap(old_passphrase)?;
        Self::wrap(&data_key, new_passphrase, self.wrapped_data_key.cipher)
    }
}
