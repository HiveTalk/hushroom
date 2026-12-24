//! NIP-46 Nostr Remote Signer (Nostr Connect / Bunker) client.
//!
//! Supports:
//! - `bunker://<remote_pubkey>?relay=wss://...&secret=...`
//! - NIP-05 discovery (`user@domain`) reading `.well-known/nostr.json`
//! - Client-initiated `nostrconnect://<client_pubkey>?relay=...&secret=...&perms=...&name=Hushroom`
//! - Encrypted JSON-RPC over `kind: 24133` using NIP-44 v2
//! - `auth_url` challenge handling

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use url::{Url, form_urlencoded};

use super::bech32::normalize_pubkey;
use super::event::{Filter, NostrEvent};
use super::keys::NostrKeys;
use super::relay::{RelayPool, now_unix_secs};
use crate::nostr::relay::normalize_relays;

pub const NIP46_KIND: u16 = 24133;
pub const DEFAULT_NIP46_RELAYS: &[&str] = &[
    "wss://relay.nsec.app",
    "wss://relay.damus.io",
    "wss://nos.lol",
];
pub const DEFAULT_NIP46_PERMS: &str = "get_public_key,sign_event,nip44_encrypt,nip44_decrypt,ping";
const DEFAULT_RPC_TIMEOUT_SECS: u64 = 90;

pub type AuthUrlCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nip46Error {
    InvalidUri(String),
    Nip05(String),
    Crypto(String),
    Transport(String),
    Timeout,
    Remote(String),
    Protocol(String),
}

impl fmt::Display for Nip46Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUri(m) => write!(f, "invalid NIP-46 URI: {m}"),
            Self::Nip05(m) => write!(f, "NIP-05 lookup failed: {m}"),
            Self::Crypto(m) => write!(f, "NIP-46 encryption error: {m}"),
            Self::Transport(m) => write!(f, "NIP-46 relay transport error: {m}"),
            Self::Timeout => write!(f, "remote signer timed out waiting for approval"),
            Self::Remote(m) => write!(f, "remote signer rejected request: {m}"),
            Self::Protocol(m) => write!(f, "NIP-46 protocol error: {m}"),
        }
    }
}

impl std::error::Error for Nip46Error {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nip46SessionConfig {
    pub signer_pubkey: String,
    pub user_pubkey: String,
    pub relays: Vec<String>,
    pub client_secret: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BunkerTarget {
    pub remote_signer_pubkey: String,
    pub relays: Vec<String>,
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RpcRequest {
    id: String,
    method: String,
    params: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RpcResponse {
    id: String,
    #[serde(default)]
    result: String,
    #[serde(default)]
    error: Option<String>,
}

/// Abstract NIP-46 relay transport so tests can run against in-memory signers offline.
pub trait Nip46Transport: Send + Sync {
    fn subscribe_replies(
        &self,
        client_pubkey: &str,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<mpsc::UnboundedReceiver<NostrEvent>, Nip46Error>>
                + Send
                + '_,
        >,
    >;

    fn publish_request(
        &self,
        event: NostrEvent,
    ) -> Pin<Box<dyn Future<Output = Result<(), Nip46Error>> + Send + '_>>;

    fn shutdown(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

/// RelayPool-backed NIP-46 transport using dedicated bunker relays.
pub struct RelayPoolNip46Transport {
    pool: Arc<RelayPool>,
    relays: Vec<String>,
}

impl RelayPoolNip46Transport {
    pub fn new(relays: Vec<String>) -> Result<Self, Nip46Error> {
        let relays = normalize_relays(&relays);
        if relays.is_empty() {
            return Err(Nip46Error::InvalidUri(
                "at least one wss:// relay is required".into(),
            ));
        }
        let pool = Arc::new(RelayPool::new(None));
        Ok(Self { pool, relays })
    }

    pub fn from_pool(pool: Arc<RelayPool>, relays: Vec<String>) -> Self {
        let relays = normalize_relays(&relays);
        Self { pool, relays }
    }
}

impl Nip46Transport for RelayPoolNip46Transport {
    fn subscribe_replies(
        &self,
        client_pubkey: &str,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<mpsc::UnboundedReceiver<NostrEvent>, Nip46Error>>
                + Send
                + '_,
        >,
    > {
        let client_pubkey = client_pubkey.to_string();
        Box::pin(async move {
            let mut filter = Filter {
                kinds: Some(vec![NIP46_KIND]),
                since: Some(now_unix_secs().saturating_sub(30)),
                ..Default::default()
            };
            filter.tags.insert('p', vec![client_pubkey]);

            let peers = self.pool.peers_for(&self.relays).await;
            if peers.is_empty() {
                return Err(Nip46Error::Transport("no valid NIP-46 relays".into()));
            }
            let (tx, rx) = mpsc::unbounded_channel();
            let seen = Arc::new(tokio::sync::Mutex::new(HashSet::new()));
            for peer in peers {
                let mut sub = peer.subscribe(vec![filter.clone()]);
                let tx_clone = tx.clone();
                let seen_clone = seen.clone();
                tokio::spawn(async move {
                    while let Some(item) = sub.recv().await {
                        if let super::relay::SubscriptionItem::Event(ev) = item
                            && seen_clone.lock().await.insert(ev.id.clone())
                            && tx_clone.send(ev).is_err()
                        {
                            break;
                        }
                    }
                });
            }
            Ok(rx)
        })
    }

    fn publish_request(
        &self,
        event: NostrEvent,
    ) -> Pin<Box<dyn Future<Output = Result<(), Nip46Error>> + Send + '_>> {
        Box::pin(async move {
            self.pool
                .publish(&self.relays, event, Duration::from_secs(15))
                .await
                .map(|_| ())
                .map_err(Nip46Error::Transport)
        })
    }

    fn shutdown(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            self.pool.close_all().await;
        })
    }
}

/// Parse `bunker://<remote_pubkey>?relay=...&secret=...`.
pub fn parse_bunker_uri(input: &str) -> Result<BunkerTarget, Nip46Error> {
    let trimmed = input.trim();
    if !trimmed.starts_with("bunker://") {
        return Err(Nip46Error::InvalidUri(
            "URI must start with bunker://".into(),
        ));
    }
    let url = Url::parse(trimmed).map_err(|e| Nip46Error::InvalidUri(e.to_string()))?;
    let host = url
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| Nip46Error::InvalidUri("missing remote signer pubkey".into()))?;
    let remote_signer_pubkey = normalize_pubkey(host).ok_or_else(|| {
        Nip46Error::InvalidUri("invalid remote signer pubkey (expected 64-hex or npub1...)".into())
    })?;

    let mut raw_relays = Vec::new();
    let mut secret: Option<String> = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "relay" => {
                let r = v.trim();
                if !r.is_empty() {
                    raw_relays.push(r.to_string());
                }
            }
            "secret" => {
                let s = v.trim();
                if !s.is_empty() {
                    secret = Some(s.to_string());
                }
            }
            _ => {}
        }
    }
    let relays = normalize_relays(&raw_relays);
    if relays.is_empty() {
        return Err(Nip46Error::InvalidUri(
            "bunker:// URI must include at least one ?relay=wss://... parameter".into(),
        ));
    }

    Ok(BunkerTarget {
        remote_signer_pubkey,
        relays,
        secret,
    })
}

/// Parse a NIP-05 `.well-known/nostr.json` response body for `name` into a `BunkerTarget`.
pub fn parse_nip05_json(name: &str, body: &Value) -> Result<BunkerTarget, Nip46Error> {
    let raw_pk = body
        .get("names")
        .and_then(|m| m.get(name))
        .and_then(Value::as_str)
        .ok_or_else(|| Nip46Error::Nip05(format!("no pubkey found for '{name}'")))?;
    let pubkey = normalize_pubkey(raw_pk)
        .ok_or_else(|| Nip46Error::Nip05(format!("invalid pubkey '{raw_pk}'")))?;

    let extract_relays = |section: &str| -> Vec<String> {
        let Some(arr) = body
            .get(section)
            .and_then(|m| m.get(&pubkey))
            .and_then(Value::as_array)
        else {
            return Vec::new();
        };
        let raw: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        normalize_relays(&raw)
    };

    let mut relays = extract_relays("nip46");
    if relays.is_empty() {
        relays = extract_relays("relays");
    }
    if relays.is_empty() {
        relays = normalize_relays(
            &DEFAULT_NIP46_RELAYS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>(),
        );
    }

    Ok(BunkerTarget {
        remote_signer_pubkey: pubkey,
        relays,
        secret: None,
    })
}

/// Resolve a NIP-05 identifier (`user@domain`) via HTTPS `.well-known/nostr.json`.
pub async fn resolve_nip05_bunker(identifier: &str) -> Result<BunkerTarget, Nip46Error> {
    let trimmed = identifier.trim();
    let (name, domain) = if let Some((n, d)) = trimmed.split_once('@') {
        (n.trim(), d.trim())
    } else {
        ("_", trimmed)
    };
    if name.is_empty() || domain.is_empty() || !domain.contains('.') {
        return Err(Nip46Error::Nip05(
            "expected a NIP-05 address like user@domain.com".into(),
        ));
    }

    let encoded_name: String = form_urlencoded::byte_serialize(name.as_bytes()).collect();
    let url = format!("https://{domain}/.well-known/nostr.json?name={encoded_name}");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| Nip46Error::Nip05(e.to_string()))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| Nip46Error::Nip05(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(Nip46Error::Nip05(format!("HTTP {}", resp.status())));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| Nip46Error::Nip05(e.to_string()))?;
    let body: Value = serde_json::from_str(&text).map_err(|e| Nip46Error::Nip05(e.to_string()))?;
    parse_nip05_json(name, &body)
}

/// Parse either a `bunker://...` URI or resolve a `user@domain` NIP-05 identifier.
pub async fn parse_bunker_or_nip05(input: &str) -> Result<BunkerTarget, Nip46Error> {
    let trimmed = input.trim();
    if trimmed.starts_with("bunker://") {
        parse_bunker_uri(trimmed)
    } else if trimmed.contains('@') {
        resolve_nip05_bunker(trimmed).await
    } else {
        Err(Nip46Error::InvalidUri(
            "enter a bunker:// URI or a user@domain NIP-05 address".into(),
        ))
    }
}

/// Active NIP-46 remote signer session.
pub struct Nip46Client {
    client_keys: Arc<NostrKeys>,
    signer_pubkey: String,
    signer_pubkey_bytes: [u8; 32],
    user_pubkey: String,
    user_pubkey_bytes: [u8; 32],
    relays: Vec<String>,
    transport: Arc<dyn Nip46Transport>,
    pending: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<RpcResponse>>>>,
    auth_url_cb: RwLock<Option<AuthUrlCallback>>,
    req_seq: AtomicU64,
    rx_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Drop for Nip46Client {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.rx_task.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
    }
}

impl Nip46Client {
    pub fn client_keys(&self) -> &Arc<NostrKeys> {
        &self.client_keys
    }

    pub fn signer_pubkey_hex(&self) -> &str {
        &self.signer_pubkey
    }

    pub fn user_pubkey_hex(&self) -> &str {
        &self.user_pubkey
    }

    pub fn user_pubkey_bytes(&self) -> &[u8; 32] {
        &self.user_pubkey_bytes
    }

    pub fn relays(&self) -> &[String] {
        &self.relays
    }

    pub fn session_config(&self) -> Nip46SessionConfig {
        let mut secret = [0u8; 32];
        if let Ok(bytes) = hex::decode(self.client_keys.secret_hex())
            && bytes.len() == 32
        {
            secret.copy_from_slice(&bytes);
        }
        Nip46SessionConfig {
            signer_pubkey: self.signer_pubkey.clone(),
            user_pubkey: self.user_pubkey.clone(),
            relays: self.relays.clone(),
            client_secret: secret,
        }
    }

    pub fn set_auth_url_callback(&self, cb: Option<AuthUrlCallback>) {
        if let Ok(mut guard) = self.auth_url_cb.write() {
            *guard = cb;
        }
    }

    pub async fn shutdown(&self) {
        if let Ok(mut guard) = self.rx_task.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
        if let Ok(mut guard) = self.pending.lock() {
            guard.clear();
        }
        self.transport.shutdown().await;
    }

    /// Connect using a parsed `bunker://` (or NIP-05 resolved) target on real WebSocket relays.
    pub async fn connect_bunker(
        target: BunkerTarget,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, Nip46Error> {
        let transport: Arc<dyn Nip46Transport> =
            Arc::new(RelayPoolNip46Transport::new(target.relays.clone())?);
        Self::connect_bunker_with_transport(target, transport, auth_url_cb).await
    }

    pub async fn connect_bunker_with_transport(
        target: BunkerTarget,
        transport: Arc<dyn Nip46Transport>,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, Nip46Error> {
        let client_keys = Arc::new(NostrKeys::generate());
        let rx = transport
            .subscribe_replies(client_keys.public_key_hex())
            .await?;

        let signer_pk_bytes = decode_pubkey32(&target.remote_signer_pubkey)?;
        let provisional = Arc::new(Self::build_with_rx(
            client_keys,
            target.remote_signer_pubkey.clone(),
            signer_pk_bytes,
            target.remote_signer_pubkey.clone(),
            signer_pk_bytes,
            target.relays.clone(),
            transport,
            rx,
            auth_url_cb.clone(),
        ));

        let secret = target.secret.unwrap_or_default();
        let _ = provisional
            .send_rpc(
                "connect",
                vec![
                    target.remote_signer_pubkey.clone(),
                    secret,
                    DEFAULT_NIP46_PERMS.to_string(),
                ],
                DEFAULT_RPC_TIMEOUT_SECS,
            )
            .await?;

        let raw_user_pk = provisional.fetch_user_pubkey_raw().await?;
        let user_pk = normalize_pubkey(&raw_user_pk)
            .ok_or_else(|| Nip46Error::Protocol(format!("invalid user pubkey '{raw_user_pk}'")))?;
        let user_pk_bytes = decode_pubkey32(&user_pk)?;

        if user_pk == provisional.user_pubkey {
            Ok(provisional)
        } else {
            Ok(provisional.with_user_pubkey(user_pk, user_pk_bytes))
        }
    }

    /// Restore a saved NIP-46 session immediately without blocking offline startup.
    pub async fn from_saved(
        config: Nip46SessionConfig,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, Nip46Error> {
        let transport: Arc<dyn Nip46Transport> =
            Arc::new(RelayPoolNip46Transport::new(config.relays.clone())?);
        Self::from_saved_with_transport(config, transport, auth_url_cb).await
    }

    pub async fn from_saved_with_transport(
        config: Nip46SessionConfig,
        transport: Arc<dyn Nip46Transport>,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Self>, Nip46Error> {
        let client_keys = Arc::new(
            NostrKeys::from_secret_bytes(config.client_secret)
                .map_err(|e| Nip46Error::Crypto(e.to_string()))?,
        );
        let signer_pubkey = normalize_pubkey(&config.signer_pubkey)
            .ok_or_else(|| Nip46Error::InvalidUri("invalid saved signer_pubkey".into()))?;
        let user_pubkey = normalize_pubkey(&config.user_pubkey)
            .ok_or_else(|| Nip46Error::InvalidUri("invalid saved user_pubkey".into()))?;
        let signer_pk_bytes = decode_pubkey32(&signer_pubkey)?;
        let user_pk_bytes = decode_pubkey32(&user_pubkey)?;
        let rx = transport
            .subscribe_replies(client_keys.public_key_hex())
            .await?;

        Ok(Arc::new(Self::build_with_rx(
            client_keys,
            signer_pubkey,
            signer_pk_bytes,
            user_pubkey,
            user_pk_bytes,
            normalize_relays(&config.relays),
            transport,
            rx,
            auth_url_cb,
        )))
    }

    // Every argument is a different part of one connection, built once.
    #[allow(clippy::too_many_arguments)]
    fn build_with_rx(
        client_keys: Arc<NostrKeys>,
        signer_pubkey: String,
        signer_pubkey_bytes: [u8; 32],
        user_pubkey: String,
        user_pubkey_bytes: [u8; 32],
        relays: Vec<String>,
        transport: Arc<dyn Nip46Transport>,
        mut rx: mpsc::UnboundedReceiver<NostrEvent>,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Self {
        let pending: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<RpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let task_keys = client_keys.clone();
        let task_pending = pending.clone();
        let expected_signer = signer_pubkey.clone();

        let handle = tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if ev.kind != NIP46_KIND || ev.pubkey != expected_signer {
                    continue;
                }
                if ev.verify().is_err() {
                    continue;
                }
                let Ok(sender32) = decode_pubkey32(&ev.pubkey) else {
                    continue;
                };
                let Ok(plain) = task_keys.nip44_decrypt(&sender32, &ev.content) else {
                    continue;
                };
                let Ok(resp) = serde_json::from_str::<RpcResponse>(&plain) else {
                    continue;
                };
                if let Ok(guard) = task_pending.lock()
                    && let Some(tx) = guard.get(&resp.id)
                {
                    let _ = tx.send(resp);
                }
            }
        });

        Self {
            client_keys,
            signer_pubkey,
            signer_pubkey_bytes,
            user_pubkey,
            user_pubkey_bytes,
            relays,
            transport,
            pending,
            auth_url_cb: RwLock::new(auth_url_cb),
            req_seq: AtomicU64::new(1),
            rx_task: Mutex::new(Some(handle)),
        }
    }

    fn with_user_pubkey(
        mut self: Arc<Self>,
        user_pubkey: String,
        user_pubkey_bytes: [u8; 32],
    ) -> Arc<Self> {
        // Re-wrap moving fields cleanly if this is the sole owner (during handshake).
        if let Some(inner) = Arc::get_mut(&mut self) {
            inner.user_pubkey = user_pubkey;
            inner.user_pubkey_bytes = user_pubkey_bytes;
        }
        self
    }

    async fn fetch_user_pubkey_raw(&self) -> Result<String, Nip46Error> {
        self.send_rpc("get_public_key", vec![], DEFAULT_RPC_TIMEOUT_SECS)
            .await
    }

    pub async fn ping(&self) -> Result<String, Nip46Error> {
        self.send_rpc("ping", vec![], 30).await
    }

    pub async fn get_public_key(&self) -> Result<String, Nip46Error> {
        let raw = self.fetch_user_pubkey_raw().await?;
        normalize_pubkey(&raw)
            .ok_or_else(|| Nip46Error::Protocol(format!("invalid get_public_key result '{raw}'")))
    }

    pub async fn sign_event(
        &self,
        created_at: i64,
        kind: u16,
        tags: Vec<Vec<String>>,
        content: impl Into<String>,
    ) -> Result<NostrEvent, Nip46Error> {
        let unsigned = json!({
            "kind": kind,
            "created_at": created_at,
            "tags": tags,
            "content": content.into(),
        });
        let raw = self
            .send_rpc(
                "sign_event",
                vec![unsigned.to_string()],
                DEFAULT_RPC_TIMEOUT_SECS,
            )
            .await?;

        let mut val: Value = serde_json::from_str(&raw)
            .map_err(|e| Nip46Error::Protocol(format!("invalid signed event JSON: {e}")))?;
        normalize_event_hex_fields(&mut val);
        let ev = NostrEvent::from_json_value(&val, None)
            .map_err(|e| Nip46Error::Protocol(format!("invalid signed event: {e}")))?;
        ev.verify()
            .map_err(|e| Nip46Error::Protocol(format!("signed event verification failed: {e}")))?;
        if ev.pubkey != self.user_pubkey {
            return Err(Nip46Error::Protocol(format!(
                "signed event pubkey {} != expected user pubkey {}",
                ev.pubkey, self.user_pubkey
            )));
        }
        Ok(ev)
    }

    pub async fn nip44_encrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        plaintext: &str,
    ) -> Result<String, Nip46Error> {
        self.send_rpc(
            "nip44_encrypt",
            vec![hex::encode(peer_pubkey32), plaintext.to_string()],
            DEFAULT_RPC_TIMEOUT_SECS,
        )
        .await
    }

    pub async fn nip44_decrypt(
        &self,
        peer_pubkey32: &[u8; 32],
        payload: &str,
    ) -> Result<String, Nip46Error> {
        self.send_rpc(
            "nip44_decrypt",
            vec![hex::encode(peer_pubkey32), payload.to_string()],
            DEFAULT_RPC_TIMEOUT_SECS,
        )
        .await
    }

    async fn send_rpc(
        &self,
        method: &str,
        params: Vec<String>,
        timeout_secs: u64,
    ) -> Result<String, Nip46Error> {
        let seq = self.req_seq.fetch_add(1, Ordering::Relaxed);
        let nonce_pk = NostrKeys::generate()
            .public_key_hex()
            .chars()
            .take(8)
            .collect::<String>();
        let id = format!("hushroom-{seq}-{nonce_pk}");

        let req = RpcRequest {
            id: id.clone(),
            method: method.to_string(),
            params,
        };
        let req_json =
            serde_json::to_string(&req).map_err(|e| Nip46Error::Protocol(e.to_string()))?;
        let encrypted = self
            .client_keys
            .nip44_encrypt(&self.signer_pubkey_bytes, &req_json)
            .map_err(|e| Nip46Error::Crypto(e.to_string()))?;

        let event = NostrEvent::build_signed(
            &self.client_keys,
            now_unix_secs(),
            NIP46_KIND,
            vec![vec!["p".into(), self.signer_pubkey.clone()]],
            encrypted,
        )
        .map_err(|e| Nip46Error::Crypto(e.to_string()))?;

        let (tx, mut rx) = mpsc::unbounded_channel();
        {
            let mut guard = self
                .pending
                .lock()
                .map_err(|_| Nip46Error::Protocol("pending map poisoned".into()))?;
            guard.insert(id.clone(), tx);
        }

        if let Err(err) = self.transport.publish_request(event).await {
            if let Ok(mut guard) = self.pending.lock() {
                guard.remove(&id);
            }
            return Err(err);
        }

        let res = loop {
            match tokio::time::timeout(Duration::from_secs(timeout_secs), rx.recv()).await {
                Ok(Some(resp)) => {
                    if resp.result == "auth_url" {
                        if let Some(url) = resp
                            .error
                            .as_deref()
                            .map(str::trim)
                            .filter(|u| !u.is_empty())
                            && let Ok(cb_guard) = self.auth_url_cb.read()
                            && let Some(cb) = cb_guard.as_ref()
                        {
                            cb(url.to_string());
                        }
                        continue;
                    }
                    if let Some(err) = resp.error.filter(|s| !s.trim().is_empty()) {
                        break Err(Nip46Error::Remote(err));
                    }
                    break Ok(resp.result);
                }
                Ok(None) => break Err(Nip46Error::Transport("reply stream closed".into())),
                Err(_) => break Err(Nip46Error::Timeout),
            }
        };

        if let Ok(mut guard) = self.pending.lock() {
            guard.remove(&id);
        }
        res
    }
}

/// Pending client-initiated `nostrconnect://` handshake (displayed as QR / copyable URI).
#[derive(Clone)]
pub struct NostrConnectPending {
    client_keys: Arc<NostrKeys>,
    secret: String,
    relays: Vec<String>,
    app_name: String,
}

impl NostrConnectPending {
    pub fn new(relays: Option<Vec<String>>) -> Self {
        let relays = match relays {
            Some(r) if !normalize_relays(&r).is_empty() => normalize_relays(&r),
            _ => normalize_relays(
                &DEFAULT_NIP46_RELAYS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect::<Vec<_>>(),
            ),
        };
        let secret = NostrKeys::generate()
            .public_key_hex()
            .chars()
            .take(24)
            .collect();
        Self {
            client_keys: Arc::new(NostrKeys::generate()),
            secret,
            relays,
            app_name: "Hushroom".to_string(),
        }
    }

    pub fn client_pubkey_hex(&self) -> &str {
        self.client_keys.public_key_hex()
    }

    pub fn relays(&self) -> &[String] {
        &self.relays
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    pub fn uri(&self) -> String {
        let mut ser = form_urlencoded::Serializer::new(String::new());
        for relay in &self.relays {
            ser.append_pair("relay", relay);
        }
        ser.append_pair("perms", DEFAULT_NIP46_PERMS);
        ser.append_pair("name", &self.app_name);
        ser.append_pair("secret", &self.secret);
        format!(
            "nostrconnect://{}?{}",
            self.client_keys.public_key_hex(),
            ser.finish()
        )
    }

    /// Wait for the mobile signer to scan and connect on real WebSocket relays.
    pub async fn wait_connected(
        self,
        timeout_secs: u64,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Nip46Client>, Nip46Error> {
        let transport: Arc<dyn Nip46Transport> =
            Arc::new(RelayPoolNip46Transport::new(self.relays.clone())?);
        self.wait_connected_with_transport(transport, timeout_secs, auth_url_cb)
            .await
    }

    pub async fn wait_connected_with_transport(
        self,
        transport: Arc<dyn Nip46Transport>,
        timeout_secs: u64,
        auth_url_cb: Option<AuthUrlCallback>,
    ) -> Result<Arc<Nip46Client>, Nip46Error> {
        let mut rx = transport
            .subscribe_replies(self.client_keys.public_key_hex())
            .await?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
        let (signer_pubkey, signer_pubkey_bytes) = loop {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(Nip46Error::Timeout);
            }
            let remaining = deadline - now;
            let ev = match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(ev)) => ev,
                Ok(None) => return Err(Nip46Error::Transport("relay subscription ended".into())),
                Err(_) => return Err(Nip46Error::Timeout),
            };
            if ev.kind != NIP46_KIND || ev.verify().is_err() {
                continue;
            }
            let Ok(sender32) = decode_pubkey32(&ev.pubkey) else {
                continue;
            };
            let Ok(plain) = self.client_keys.nip44_decrypt(&sender32, &ev.content) else {
                continue;
            };
            let Ok(resp) = serde_json::from_str::<RpcResponse>(&plain) else {
                continue;
            };
            if resp.result == self.secret || resp.result == "ack" {
                break (ev.pubkey.clone(), sender32);
            }
        };

        let client = Arc::new(Nip46Client::build_with_rx(
            self.client_keys,
            signer_pubkey.clone(),
            signer_pubkey_bytes,
            signer_pubkey,
            signer_pubkey_bytes,
            self.relays,
            transport,
            rx,
            auth_url_cb,
        ));
        let raw_user_pk = client.fetch_user_pubkey_raw().await?;
        let user_pk = normalize_pubkey(&raw_user_pk)
            .ok_or_else(|| Nip46Error::Protocol(format!("invalid user pubkey '{raw_user_pk}'")))?;
        let user_pk_bytes = decode_pubkey32(&user_pk)?;
        if user_pk == client.user_pubkey {
            Ok(client)
        } else {
            Ok(client.with_user_pubkey(user_pk, user_pk_bytes))
        }
    }
}

fn decode_pubkey32(hex_pk: &str) -> Result<[u8; 32], Nip46Error> {
    let bytes = hex::decode(hex_pk)
        .map_err(|_| Nip46Error::Protocol(format!("invalid hex pubkey '{hex_pk}'")))?;
    bytes
        .try_into()
        .map_err(|_| Nip46Error::Protocol("pubkey must be 32 bytes".into()))
}

fn normalize_event_hex_fields(val: &mut Value) {
    if let Some(obj) = val.as_object_mut() {
        for field in ["id", "pubkey", "sig"] {
            if let Some(s) = obj
                .get(field)
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
            {
                obj.insert(field.into(), Value::String(s));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::Mutex as AsyncMutex;

    struct MockRemoteSigner {
        signer_keys: Arc<NostrKeys>,
        user_keys: Arc<NostrKeys>,
        require_secret: Option<String>,
        send_auth_url_once: std::sync::atomic::AtomicBool,
        subs: AsyncMutex<Vec<mpsc::UnboundedSender<NostrEvent>>>,
    }

    impl MockRemoteSigner {
        fn new(
            signer_keys: Arc<NostrKeys>,
            user_keys: Arc<NostrKeys>,
            require_secret: Option<String>,
        ) -> Arc<Self> {
            Arc::new(Self {
                signer_keys,
                user_keys,
                require_secret,
                send_auth_url_once: std::sync::atomic::AtomicBool::new(false),
                subs: AsyncMutex::new(Vec::new()),
            })
        }

        async fn broadcast(&self, ev: NostrEvent) {
            let guard = self.subs.lock().await;
            for tx in guard.iter() {
                let _ = tx.send(ev.clone());
            }
        }

        async fn handle_client_event(&self, ev: NostrEvent) -> Result<(), Nip46Error> {
            let sender32 = decode_pubkey32(&ev.pubkey)?;
            let plain = self
                .signer_keys
                .nip44_decrypt(&sender32, &ev.content)
                .map_err(|e| Nip46Error::Crypto(e.to_string()))?;
            let req: RpcRequest =
                serde_json::from_str(&plain).map_err(|e| Nip46Error::Protocol(e.to_string()))?;

            if self
                .send_auth_url_once
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                let auth_resp = RpcResponse {
                    id: req.id.clone(),
                    result: "auth_url".into(),
                    error: Some("https://signer.example/approve/1".into()),
                };
                self.send_response(&ev.pubkey, &sender32, &auth_resp)
                    .await?;
            }

            let resp = match req.method.as_str() {
                "connect" => {
                    let got = req.params.get(1).cloned().unwrap_or_default();
                    if let Some(exp) = &self.require_secret {
                        if &got != exp {
                            RpcResponse {
                                id: req.id,
                                result: String::new(),
                                error: Some("bad secret".into()),
                            }
                        } else {
                            RpcResponse {
                                id: req.id,
                                result: "ack".into(),
                                error: None,
                            }
                        }
                    } else {
                        RpcResponse {
                            id: req.id,
                            result: "ack".into(),
                            error: None,
                        }
                    }
                }
                "get_public_key" => RpcResponse {
                    id: req.id,
                    result: self.user_keys.public_key_hex().to_string(),
                    error: None,
                },
                "ping" => RpcResponse {
                    id: req.id,
                    result: "pong".into(),
                    error: None,
                },
                "sign_event" => {
                    let draft: Value = serde_json::from_str(&req.params[0]).unwrap();
                    let kind = draft["kind"].as_u64().unwrap() as u16;
                    let created_at = draft["created_at"].as_i64().unwrap();
                    let content = draft["content"].as_str().unwrap();
                    let tags: Vec<Vec<String>> =
                        serde_json::from_value(draft["tags"].clone()).unwrap();
                    let signed =
                        NostrEvent::build_signed(&self.user_keys, created_at, kind, tags, content)
                            .unwrap();
                    // Deliberately uppercase id/pubkey/sig to exercise normalization.
                    let mut v = serde_json::to_value(&signed).unwrap();
                    for k in ["id", "pubkey", "sig"] {
                        let up = v[k].as_str().unwrap().to_ascii_uppercase();
                        v[k] = Value::String(up);
                    }
                    RpcResponse {
                        id: req.id,
                        result: v.to_string(),
                        error: None,
                    }
                }
                "nip44_encrypt" => {
                    let peer = decode_pubkey32(&req.params[0]).unwrap();
                    let ct = self.user_keys.nip44_encrypt(&peer, &req.params[1]).unwrap();
                    RpcResponse {
                        id: req.id,
                        result: ct,
                        error: None,
                    }
                }
                "nip44_decrypt" => {
                    let peer = decode_pubkey32(&req.params[0]).unwrap();
                    let pt = self.user_keys.nip44_decrypt(&peer, &req.params[1]).unwrap();
                    RpcResponse {
                        id: req.id,
                        result: pt,
                        error: None,
                    }
                }
                other => RpcResponse {
                    id: req.id,
                    result: String::new(),
                    error: Some(format!("unsupported {other}")),
                },
            };

            self.send_response(&ev.pubkey, &sender32, &resp).await
        }

        async fn send_response(
            &self,
            client_pk: &str,
            client_pk32: &[u8; 32],
            resp: &RpcResponse,
        ) -> Result<(), Nip46Error> {
            let ct = self
                .signer_keys
                .nip44_encrypt(client_pk32, &serde_json::to_string(resp).unwrap())
                .unwrap();
            let ev = NostrEvent::build_signed(
                &self.signer_keys,
                now_unix_secs(),
                NIP46_KIND,
                vec![vec!["p".into(), client_pk.to_string()]],
                ct,
            )
            .unwrap();
            self.broadcast(ev).await;
            Ok(())
        }
    }

    impl Nip46Transport for MockRemoteSigner {
        fn subscribe_replies(
            &self,
            _client_pubkey: &str,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<mpsc::UnboundedReceiver<NostrEvent>, Nip46Error>>
                    + Send
                    + '_,
            >,
        > {
            Box::pin(async move {
                let (tx, rx) = mpsc::unbounded_channel();
                self.subs.lock().await.push(tx);
                Ok(rx)
            })
        }

        fn publish_request(
            &self,
            event: NostrEvent,
        ) -> Pin<Box<dyn Future<Output = Result<(), Nip46Error>> + Send + '_>> {
            Box::pin(async move { self.handle_client_event(event).await })
        }
    }

    #[test]
    fn parses_bunker_uri_and_nip05_json() {
        let keys = NostrKeys::generate();
        let pk = keys.public_key_hex();
        let npub = keys.npub();

        let uri = format!(
            "bunker://{pk}?relay=wss%3A%2F%2Frelay.nsec.app&relay=wss://relay.damus.io&secret=s3cr3t"
        );
        let parsed = parse_bunker_uri(&uri).expect("parse hex bunker");
        assert_eq!(parsed.remote_signer_pubkey, pk);
        assert_eq!(parsed.relays.len(), 2);
        assert_eq!(parsed.secret.as_deref(), Some("s3cr3t"));

        let npub_uri = format!("bunker://{npub}?relay=wss://nos.lol");
        let parsed2 = parse_bunker_uri(&npub_uri).expect("parse npub bunker");
        assert_eq!(parsed2.remote_signer_pubkey, pk);
        assert_eq!(parsed2.secret, None);

        assert!(parse_bunker_uri("https://example.com").is_err());
        assert!(parse_bunker_uri(&format!("bunker://{pk}")).is_err());

        let doc = json!({
            "names": { "alice": pk },
            "nip46": { pk: ["wss://relay.nsec.app"] }
        });
        let nip05 = parse_nip05_json("alice", &doc).expect("parse nip05");
        assert_eq!(nip05.remote_signer_pubkey, pk);
        assert_eq!(nip05.relays, vec!["wss://relay.nsec.app".to_string()]);
    }

    #[tokio::test]
    async fn bunker_rpc_auth_url_and_nostrconnect_roundtrip() {
        let signer_keys = Arc::new(NostrKeys::generate());
        let user_keys = Arc::new(NostrKeys::generate());
        let mock = MockRemoteSigner::new(
            signer_keys.clone(),
            user_keys.clone(),
            Some("sec123".into()),
        );
        mock.send_auth_url_once
            .store(true, std::sync::atomic::Ordering::SeqCst);

        let seen_auth = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_auth_cb = seen_auth.clone();
        let cb: AuthUrlCallback = Arc::new(move |u| {
            seen_auth_cb.lock().unwrap().push(u);
        });

        let target = BunkerTarget {
            remote_signer_pubkey: signer_keys.public_key_hex().to_string(),
            relays: vec!["wss://relay.nsec.app".into()],
            secret: Some("sec123".into()),
        };
        let client = Nip46Client::connect_bunker_with_transport(target, mock.clone(), Some(cb))
            .await
            .expect("bunker connect");
        assert_eq!(client.user_pubkey_hex(), user_keys.public_key_hex());
        assert_eq!(
            *seen_auth.lock().unwrap(),
            vec!["https://signer.example/approve/1".to_string()]
        );

        let signed = client
            .sign_event(1_700_000_000, 1, vec![], "hello remote")
            .await
            .expect("sign_event");
        assert_eq!(signed.pubkey, user_keys.public_key_hex());
        assert!(signed.verify().is_ok());

        let peer = NostrKeys::generate();
        let ct = client
            .nip44_encrypt(peer.public_key_bytes(), "secret note")
            .await
            .expect("encrypt");
        let pt_via_peer = peer
            .nip44_decrypt(client.user_pubkey_bytes(), &ct)
            .expect("peer decrypt");
        assert_eq!(pt_via_peer, "secret note");
        let pt_via_remote = client
            .nip44_decrypt(peer.public_key_bytes(), &ct)
            .await
            .expect("remote decrypt");
        assert_eq!(pt_via_remote, "secret note");

        // Now test nostrconnect:// handshake where signer != user key.
        let pending = NostrConnectPending::new(Some(vec!["wss://relay.nsec.app".into()]));
        assert!(pending.uri().starts_with("nostrconnect://"));
        let client_pk_hex = pending.client_pubkey_hex().to_string();
        let client_pk32 = decode_pubkey32(&client_pk_hex).unwrap();
        let secret = pending.secret().to_string();

        let mock_clone = mock.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let resp = RpcResponse {
                id: "init-1".into(),
                result: secret,
                error: None,
            };
            mock_clone
                .send_response(&client_pk_hex, &client_pk32, &resp)
                .await
                .unwrap();
        });

        let nc_client = pending
            .wait_connected_with_transport(mock, 5, None)
            .await
            .expect("nostrconnect handshake");
        assert_eq!(nc_client.user_pubkey_hex(), user_keys.public_key_hex());
        assert_eq!(nc_client.signer_pubkey_hex(), signer_keys.public_key_hex());
    }
}
