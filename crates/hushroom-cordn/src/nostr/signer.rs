//! Unified Nostr signing abstraction supporting local keys (`NostrKeys`)
//! and NIP-46 remote bunker signers (`Nip46Client`).

use std::fmt;
use std::sync::Arc;

use super::bech32::encode_npub;
use super::event::NostrEvent;
use super::keys::NostrKeys;
use super::nip46::{Nip46Client, Nip46Error};
use super::relay::now_unix_secs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignerError {
    Local(String),
    Remote(Nip46Error),
}

impl fmt::Display for SignerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(e) => write!(f, "{e}"),
            Self::Remote(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SignerError {}

impl From<Nip46Error> for SignerError {
    fn from(value: Nip46Error) -> Self {
        Self::Remote(value)
    }
}

#[derive(Clone)]
pub enum AccountSigner {
    Local(Arc<NostrKeys>),
    Nip46(Arc<Nip46Client>),
}

impl From<Arc<NostrKeys>> for AccountSigner {
    fn from(keys: Arc<NostrKeys>) -> Self {
        Self::Local(keys)
    }
}

impl From<NostrKeys> for AccountSigner {
    fn from(keys: NostrKeys) -> Self {
        Self::Local(Arc::new(keys))
    }
}

impl From<Arc<Nip46Client>> for AccountSigner {
    fn from(client: Arc<Nip46Client>) -> Self {
        Self::Nip46(client)
    }
}

impl AccountSigner {
    pub fn pubkey_hex(&self) -> &str {
        match self {
            Self::Local(k) => k.public_key_hex(),
            Self::Nip46(c) => c.user_pubkey_hex(),
        }
    }

    pub fn pubkey_bytes(&self) -> [u8; 32] {
        match self {
            Self::Local(k) => *k.public_key_bytes(),
            Self::Nip46(c) => *c.user_pubkey_bytes(),
        }
    }

    pub fn npub(&self) -> String {
        match self {
            Self::Local(k) => k.npub(),
            Self::Nip46(c) => {
                encode_npub(c.user_pubkey_hex()).unwrap_or_else(|| c.user_pubkey_hex().to_string())
            }
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Nip46(_))
    }

    pub fn local_keys(&self) -> Option<&Arc<NostrKeys>> {
        match self {
            Self::Local(k) => Some(k),
            Self::Nip46(_) => None,
        }
    }

    pub fn nip46_client(&self) -> Option<&Arc<Nip46Client>> {
        match self {
            Self::Local(_) => None,
            Self::Nip46(c) => Some(c),
        }
    }

    pub fn nip46_relays(&self) -> Option<Vec<String>> {
        match self {
            Self::Local(_) => None,
            Self::Nip46(c) => Some(c.relays().to_vec()),
        }
    }

    pub async fn shutdown(&self) {
        if let Self::Nip46(c) = self {
            c.shutdown().await;
        }
    }

    pub async fn sign_event(
        &self,
        created_at: i64,
        kind: u16,
        tags: Vec<Vec<String>>,
        content: impl Into<String>,
    ) -> Result<NostrEvent, SignerError> {
        let content = content.into();
        match self {
            Self::Local(k) => NostrEvent::build_signed(k, created_at, kind, tags, content)
                .map_err(|e| SignerError::Local(e.to_string())),
            Self::Nip46(c) => Ok(c.sign_event(created_at, kind, tags, content).await?),
        }
    }

    pub async fn sign_event_now(
        &self,
        kind: u16,
        tags: Vec<Vec<String>>,
        content: impl Into<String>,
    ) -> Result<NostrEvent, SignerError> {
        self.sign_event(now_unix_secs(), kind, tags, content).await
    }

    pub async fn nip44_encrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        plaintext: &str,
    ) -> Result<String, SignerError> {
        match self {
            Self::Local(k) => k
                .nip44_encrypt(peer_pubkey32, plaintext)
                .map_err(|e| SignerError::Local(e.to_string())),
            Self::Nip46(c) => Ok(c.nip44_encrypt(peer_pubkey32, plaintext).await?),
        }
    }

    pub async fn nip44_decrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        payload: &str,
    ) -> Result<String, SignerError> {
        match self {
            Self::Local(k) => k
                .nip44_decrypt(peer_pubkey32, payload)
                .map_err(|e| SignerError::Local(e.to_string())),
            Self::Nip46(c) => Ok(c.nip44_decrypt(peer_pubkey32, payload).await?),
        }
    }
}
