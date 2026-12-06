//! Nostr secp256k1 keypair & BIP-340 Schnorr operations backed by `k256`.

use crate::nostr::bech32;
use crate::nostr::nip44;
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use rand::RngCore;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Debug, Error)]
pub enum KeyError {
    #[error("invalid Nostr secret key")]
    InvalidSecretKey,
    #[error("signing failed: {0}")]
    SigningFailed(String),
}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct NostrKeys {
    secret: [u8; 32],
    #[zeroize(skip)]
    pubkey: [u8; 32],
    #[zeroize(skip)]
    pubkey_hex: String,
}

impl std::fmt::Debug for NostrKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NostrKeys")
            .field("pubkey", &self.pubkey_hex)
            .finish_non_exhaustive()
    }
}

impl NostrKeys {
    /// Generates a fresh random Nostr keypair.
    pub fn generate() -> Self {
        loop {
            let mut candidate = [0u8; 32];
            rand::rng().fill_bytes(&mut candidate);
            if let Ok(keys) = Self::from_secret_bytes(candidate) {
                candidate.zeroize();
                return keys;
            }
            candidate.zeroize();
        }
    }

    pub fn from_secret_bytes(secret: [u8; 32]) -> Result<Self, KeyError> {
        let sk = SigningKey::from_bytes(&secret).map_err(|_| KeyError::InvalidSecretKey)?;
        let pk_bytes: [u8; 32] = sk
            .verifying_key()
            .to_bytes()
            .as_slice()
            .try_into()
            .map_err(|_| KeyError::InvalidSecretKey)?;
        Ok(Self {
            secret,
            pubkey: pk_bytes,
            pubkey_hex: hex::encode(pk_bytes),
        })
    }

    /// Parses `nsec1...`, `nostr:nsec1...`, or 64-char hex secret key.
    pub fn parse_secret(input: &str) -> Result<Self, KeyError> {
        let trimmed = input.trim();
        let stripped = trimmed
            .strip_prefix("nostr:")
            .or_else(|| trimmed.strip_prefix("NOSTR:"))
            .unwrap_or(trimmed)
            .trim();
        if stripped.len() == 64 && stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
            let decoded = hex::decode(stripped).map_err(|_| KeyError::InvalidSecretKey)?;
            let arr: [u8; 32] = decoded.try_into().map_err(|_| KeyError::InvalidSecretKey)?;
            return Self::from_secret_bytes(arr);
        }
        let arr = bech32::decode_nsec_to_bytes(stripped).ok_or(KeyError::InvalidSecretKey)?;
        Self::from_secret_bytes(arr)
    }

    pub fn secret_bytes(&self) -> &[u8; 32] {
        &self.secret
    }

    pub fn secret_hex(&self) -> String {
        hex::encode(self.secret)
    }

    pub fn nsec(&self) -> String {
        bech32::encode_nsec(&self.secret)
    }

    pub fn public_key_bytes(&self) -> &[u8; 32] {
        &self.pubkey
    }

    pub fn public_key_hex(&self) -> &str {
        &self.pubkey_hex
    }

    pub fn npub(&self) -> String {
        bech32::encode_bytes("npub", &self.pubkey).expect("valid 32-byte pubkey")
    }

    /// BIP-340 Schnorr signature over a 32-byte message hash.
    /// Uses all-zero aux randomness when `aux_rand` is `None` (deterministic fast path).
    pub fn sign_schnorr(
        &self,
        msg32: &[u8; 32],
        aux_rand: Option<&[u8; 32]>,
    ) -> Result<[u8; 64], KeyError> {
        let sk = SigningKey::from_bytes(&self.secret).map_err(|_| KeyError::InvalidSecretKey)?;
        let aux = aux_rand.copied().unwrap_or([0u8; 32]);
        let sig = sk
            .sign_raw(msg32, &aux)
            .map_err(|e| KeyError::SigningFailed(e.to_string()))?;
        Ok(sig.to_bytes())
    }

    /// NIP-44 v2 encrypt to an x-only 32-byte peer pubkey.
    pub fn nip44_encrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        plaintext: &str,
    ) -> Result<String, nip44::Nip44Error> {
        let conv = nip44::conversation_key(&self.secret, peer_pubkey32)?;
        nip44::encrypt(plaintext, &conv)
    }

    /// NIP-44 v2 decrypt from an x-only 32-byte peer pubkey.
    pub fn nip44_decrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        payload: &str,
    ) -> Result<String, nip44::Nip44Error> {
        let conv = nip44::conversation_key(&self.secret, peer_pubkey32)?;
        nip44::decrypt(payload, &conv)
    }
}

pub fn verify_schnorr(sig64: &[u8], msg32: &[u8], pubkey32: &[u8]) -> bool {
    if sig64.len() != 64 || msg32.len() != 32 || pubkey32.len() != 32 {
        return false;
    }
    let Ok(vk) = VerifyingKey::from_bytes(pubkey32) else {
        return false;
    };
    let Ok(sig) = Signature::try_from(sig64) else {
        return false;
    };
    vk.verify_raw(msg32, &sig).is_ok()
}

pub fn derive_pubkey(secret32: &[u8; 32]) -> Result<[u8; 32], KeyError> {
    let sk = SigningKey::from_bytes(secret32).map_err(|_| KeyError::InvalidSecretKey)?;
    sk.verifying_key()
        .to_bytes()
        .as_slice()
        .try_into()
        .map_err(|_| KeyError::InvalidSecretKey)
}

pub fn lifts_on_curve(pubkey32: &[u8]) -> bool {
    if pubkey32.len() != 32 {
        return false;
    }
    let mut compressed = [0u8; 33];
    compressed[0] = 0x02;
    compressed[1..].copy_from_slice(pubkey32);
    k256::PublicKey::from_sec1_bytes(&compressed).is_ok()
}

/// True if `input` looks like it carries a secret key (`nsec1`, `nostr:nsec1`, `ncryptsec1`).
pub fn looks_secret(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    for tok in lower.split(|c: char| c.is_whitespace() || "<>\"'()[]{}".contains(c)) {
        let clean = tok.strip_prefix("nostr:").unwrap_or(tok);
        if clean.starts_with("nsec1") || clean.starts_with("ncryptsec1") {
            return true;
        }
        if bech32::decode_nsec_to_bytes(clean).is_some() {
            return true;
        }
    }
    false
}
