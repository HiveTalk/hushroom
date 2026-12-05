//! `cordn-em-v1` encrypted media cipher (`spec/applications/encrypted-media.md` §3).
//!
//! - `key`: 32-byte `MLS-Exporter("cordn", "encrypted-media", 32)` of the carrying message's epoch
//! - `aad`: `utf8(mime) || 0x00 || utf8(filename) || 0x00 || sha256(plaintext)`
//! - `blob`: `ChaCha20-Poly1305(key, nonce, aad).encrypt(plaintext)` — nonce travels in `imeta` `n` tag, NOT prepended to `blob`!

use crate::codec::imeta::MediaReference;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::RngCore;
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MEDIA_VERSION: &str = "cordn-em-v1";
pub const NONCE_BYTES: usize = 12;
pub const TAG_BYTES: usize = 16;

#[derive(Debug, Error)]
pub enum MediaCipherError {
    #[error("invalid media key: expected 32 bytes")]
    InvalidKey,
    #[error("invalid media nonce: expected 12 bytes")]
    InvalidNonce,
    #[error("invalid media hash: expected 32 bytes")]
    InvalidHash,
    #[error("unsupported encrypted media version: {0}")]
    UnsupportedVersion(String),
    #[error("invalid media nonce hex")]
    InvalidNonceHex,
    #[error("invalid media hash hex")]
    InvalidHashHex,
    #[error("encrypted media authentication failed")]
    AuthenticationFailed,
    #[error("encrypted media integrity check failed (plaintext hash mismatch)")]
    PlaintextHashMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptedMedia {
    pub blob: Vec<u8>,
    pub nonce: [u8; NONCE_BYTES],
    pub plaintext_hash: [u8; 32],
}

impl EncryptedMedia {
    pub fn nonce_hex(&self) -> String {
        hex::encode(self.nonce)
    }

    pub fn plaintext_hash_hex(&self) -> String {
        hex::encode(self.plaintext_hash)
    }

    /// Content-store address: SHA-256 of ciphertext+tag (`blob`).
    pub fn blob_address_hex(&self) -> String {
        hex::encode(blob_address(&self.blob))
    }
}

pub fn aad(mime: &str, filename: &str, plaintext_hash: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mime.len() + 1 + filename.len() + 1 + 32);
    out.extend_from_slice(mime.as_bytes());
    out.push(0);
    out.extend_from_slice(filename.as_bytes());
    out.push(0);
    out.extend_from_slice(plaintext_hash);
    out
}

pub fn blob_address(blob: &[u8]) -> [u8; 32] {
    Sha256::digest(blob).into()
}

pub fn encrypt(
    key32: &[u8],
    plaintext: &[u8],
    mime: &str,
    filename: &str,
) -> Result<EncryptedMedia, MediaCipherError> {
    let mut nonce = [0u8; NONCE_BYTES];
    rand::rng().fill_bytes(&mut nonce);
    encrypt_with_nonce(key32, plaintext, mime, filename, nonce)
}

pub fn encrypt_with_nonce(
    key32: &[u8],
    plaintext: &[u8],
    mime: &str,
    filename: &str,
    nonce: [u8; NONCE_BYTES],
) -> Result<EncryptedMedia, MediaCipherError> {
    let key: [u8; 32] = key32
        .try_into()
        .map_err(|_| MediaCipherError::InvalidKey)?;
    let plaintext_hash: [u8; 32] = Sha256::digest(plaintext).into();
    let associated = aad(mime, filename, &plaintext_hash);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let blob = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &associated,
            },
        )
        .map_err(|_| MediaCipherError::AuthenticationFailed)?;
    Ok(EncryptedMedia {
        blob,
        nonce,
        plaintext_hash,
    })
}

pub fn decrypt(
    key32: &[u8],
    blob: &[u8],
    nonce: &[u8],
    mime: &str,
    filename: &str,
    expected_plaintext_hash: &[u8],
) -> Result<Vec<u8>, MediaCipherError> {
    let key: [u8; 32] = key32
        .try_into()
        .map_err(|_| MediaCipherError::InvalidKey)?;
    let nonce_arr: [u8; NONCE_BYTES] = nonce
        .try_into()
        .map_err(|_| MediaCipherError::InvalidNonce)?;
    let hash_arr: [u8; 32] = expected_plaintext_hash
        .try_into()
        .map_err(|_| MediaCipherError::InvalidHash)?;
    let associated = aad(mime, filename, &hash_arr);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce_arr),
            Payload {
                msg: blob,
                aad: &associated,
            },
        )
        .map_err(|_| MediaCipherError::AuthenticationFailed)?;
    let actual_hash: [u8; 32] = Sha256::digest(&plaintext).into();
    if actual_hash != hash_arr {
        return Err(MediaCipherError::PlaintextHashMismatch);
    }
    Ok(plaintext)
}

pub fn decrypt_ref(
    key32: &[u8],
    blob: &[u8],
    media_ref: &MediaReference,
) -> Result<Vec<u8>, MediaCipherError> {
    if media_ref.version != MEDIA_VERSION {
        return Err(MediaCipherError::UnsupportedVersion(
            media_ref.version.clone(),
        ));
    }
    let nonce = hex::decode(&media_ref.nonce_hex)
        .ok()
        .filter(|b| b.len() == NONCE_BYTES)
        .ok_or(MediaCipherError::InvalidNonceHex)?;
    let hash = hex::decode(&media_ref.plaintext_hash_hex)
        .ok()
        .filter(|b| b.len() == 32)
        .ok_or(MediaCipherError::InvalidHashHex)?;
    decrypt(
        key32,
        blob,
        &nonce,
        &media_ref.mime,
        &media_ref.filename,
        &hash,
    )
}
