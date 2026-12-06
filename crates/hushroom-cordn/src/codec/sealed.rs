//! spec/03 §4 sealed group payload: `base64(nonce[12] || ChaCha20-Poly1305(key, nonce, aad="")(MLSMessage))`
//! with `key = MLS-Exporter("cordn", "group-payload", 32)`.
//!
//! Nothing else is read. An MLSMessage posted without the seal is refused
//! like any other payload the key does not open: the reference client has
//! sent none since its 0.5.0, and the seal is what keeps the group's epoch
//! and the kind of each message from whoever carries it.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;
use thiserror::Error;

pub const NONCE_BYTES: usize = 12;
pub const TAG_BYTES: usize = 16;
pub const MIN_BYTES: usize = NONCE_BYTES + TAG_BYTES;

#[derive(Debug, Error)]
pub enum UnsealError {
    #[error("invalid base64")]
    InvalidBase64,
    #[error("sealed payload too short")]
    TooShort,
    #[error("sealed payload authentication failed")]
    AuthFailed,
    #[error("invalid key length")]
    InvalidKey,
}

pub struct SealedPayload;

impl SealedPayload {
    pub fn seal(key32: &[u8], mls_message: &[u8]) -> Result<String, UnsealError> {
        let mut nonce = [0u8; NONCE_BYTES];
        rand::rng().fill_bytes(&mut nonce);
        Self::seal_with_nonce(key32, mls_message, &nonce)
    }

    pub fn seal_with_nonce(
        key32: &[u8],
        mls_message: &[u8],
        nonce12: &[u8; NONCE_BYTES],
    ) -> Result<String, UnsealError> {
        let cipher =
            ChaCha20Poly1305::new_from_slice(key32).map_err(|_| UnsealError::InvalidKey)?;
        let n = Nonce::from_slice(nonce12);
        let ct = cipher
            .encrypt(
                n,
                Payload {
                    msg: mls_message,
                    aad: &[],
                },
            )
            .map_err(|_| UnsealError::AuthFailed)?;
        let mut out = Vec::with_capacity(NONCE_BYTES + ct.len());
        out.extend_from_slice(nonce12);
        out.extend_from_slice(&ct);
        Ok(B64.encode(out))
    }

    pub fn unseal(key32: &[u8], msg_64: &str) -> Result<Vec<u8>, UnsealError> {
        let payload = B64
            .decode(msg_64.trim().as_bytes())
            .map_err(|_| UnsealError::InvalidBase64)?;
        if payload.len() < MIN_BYTES {
            return Err(UnsealError::TooShort);
        }
        let cipher =
            ChaCha20Poly1305::new_from_slice(key32).map_err(|_| UnsealError::InvalidKey)?;
        let n = Nonce::from_slice(&payload[..NONCE_BYTES]);
        cipher
            .decrypt(
                n,
                Payload {
                    msg: &payload[NONCE_BYTES..],
                    aad: &[],
                },
            )
            .map_err(|_| UnsealError::AuthFailed)
    }
}
