//! spec/03 §4 sealed group payload: `base64(nonce[12] || ChaCha20-Poly1305(key, nonce, aad="")(MLSMessage))`
//! with `key = MLS-Exporter("cordn", "group-payload", 32)`.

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsealedPayload {
    Sealed(Vec<u8>),
    /// Legacy unsealed MLSMessage (`mls10`, `wire_format` in `1..=3`).
    Plain(Vec<u8>),
    Failed(String),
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

    pub fn looks_like_mls_message(bytes: &[u8]) -> bool {
        bytes.len() >= 4
            && bytes[0] == 0
            && bytes[1] == 1
            && bytes[2] == 0
            && matches!(bytes[3], 1..=3)
    }

    pub fn unseal_or_plain(key32: &[u8], msg_64: &str) -> UnsealedPayload {
        let Ok(raw) = B64.decode(msg_64.trim().as_bytes()) else {
            return UnsealedPayload::Failed("invalid base64".into());
        };
        match Self::unseal(key32, msg_64) {
            Ok(plain) => UnsealedPayload::Sealed(plain),
            Err(err) => {
                if Self::looks_like_mls_message(&raw) {
                    UnsealedPayload::Plain(raw)
                } else {
                    UnsealedPayload::Failed(err.to_string())
                }
            }
        }
    }
}
