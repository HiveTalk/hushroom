//! ContextVM async RPC & CEP-41 open-stream client over NIP-01 relays (or an in-memory transport in tests).

use crate::contextvm::cep22::{self, OversizedReceiver, ReceiverOutcome};
use crate::contextvm::contracts::{jsonrpc_progress_notification, jsonrpc_tools_call};
use crate::contextvm::giftwrap::{self, is_wrap_kind};
use crate::contextvm::{KIND_RPC, KIND_WRAP_EPHEMERAL, SIGNING_ALT, default_capability_tags};
use crate::nostr::event::{Filter, NostrEvent};
use crate::nostr::keys::NostrKeys;
use crate::nostr::relay::{RelayPool, SubscriptionItem, now_unix_millis, now_unix_secs};
use crate::nostr::signer::AccountSigner;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{Mutex, RwLock, mpsc, oneshot, watch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapMode {
    GiftWrap,
    Plain,
}

#[derive(Clone, Debug)]
pub struct ContextVmConfig {
    pub wrap_mode: WrapMode,
    pub request_timeout: Duration,
    pub retries: usize,
    pub stream_start_timeout: Duration,
    pub stream_gap_timeout: Duration,
}

impl Default for ContextVmConfig {
    fn default() -> Self {
        Self {
            wrap_mode: WrapMode::GiftWrap,
            request_timeout: Duration::from_secs(12),
            retries: 1,
            stream_start_timeout: Duration::from_secs(15),
            stream_gap_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CallOptions {
    pub timeout: Duration,
    pub retries: usize,
    pub retryable: bool,
}

impl CallOptions {
    pub fn from_config(cfg: &ContextVmConfig, retryable: bool) -> Self {
        Self {
            timeout: cfg.request_timeout,
            retries: if retryable { cfg.retries } else { 0 },
            retryable,
        }
    }
}

#[derive(Debug, Error)]
pub enum ContextVmError {
    #[error("No relay accepted publish: {0}")]
    Transport(String),
    #[error("Request timed out")]
    Timeout,
    #[error("{message}")]
    ToolError { code: Option<i64>, message: String },
    #[error("Stream stalled: {0}")]
    StreamStalled(String),
    #[error("Stream aborted: {0}")]
    StreamAborted(String),
    #[error("Protocol error: {0}")]
    Protocol(String),
}

#[derive(Clone, Debug)]
pub enum StreamItem {
    Chunk { index: i64, data: String },
    Closed,
    Result(Value),
    Error(String),
}

pub struct StreamHandle {
    pub items: mpsc::UnboundedReceiver<StreamItem>,
    abort_tx: mpsc::UnboundedSender<String>,
}

impl StreamHandle {
    pub fn abort(&self, reason: impl Into<String>) {
        let _ = self.abort_tx.send(reason.into());
    }

    /// What arrives, and the means to end the stream, apart: for a reader
    /// that hands the items to a task of its own.
    pub fn into_parts(self) -> (mpsc::UnboundedReceiver<StreamItem>, StreamAbort) {
        (self.items, StreamAbort(self.abort_tx))
    }
}

/// Ends the stream it was taken from.
pub struct StreamAbort(mpsc::UnboundedSender<String>);

impl StreamAbort {
    pub fn abort(&self, reason: impl Into<String>) {
        let _ = self.0.send(reason.into());
    }
}

#[derive(Clone, Debug)]
pub enum TransportEvent {
    Event(NostrEvent),
    Eose,
    Closed(String),
}

pub trait ContextVmTransport: Send + Sync {
    fn publish(
        &self,
        event: NostrEvent,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>>;

    fn subscribe_to(
        &self,
        recipient_pubkey: &str,
        since: i64,
    ) -> Pin<Box<dyn Future<Output = mpsc::UnboundedReceiver<TransportEvent>> + Send + '_>>;
}

/// Real `RelayPool` + set of coordinator relay URLs.
pub struct RelayTransport {
    pub pool: RelayPool,
    pub relays: Vec<String>,
}

impl RelayTransport {
    pub fn new(pool: RelayPool, relays: Vec<String>) -> Self {
        Self { pool, relays }
    }
}

impl ContextVmTransport for RelayTransport {
    fn publish(
        &self,
        event: NostrEvent,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async move {
            self.pool
                .publish(&self.relays, event, timeout)
                .await
                .map(|_| ())
        })
    }

    fn subscribe_to(
        &self,
        recipient_pubkey: &str,
        since: i64,
    ) -> Pin<Box<dyn Future<Output = mpsc::UnboundedReceiver<TransportEvent>> + Send + '_>> {
        let pk = recipient_pubkey.to_string();
        Box::pin(async move {
            let mut tags = BTreeMap::new();
            tags.insert('p', vec![pk]);
            let filter = Filter {
                kinds: Some(vec![
                    KIND_RPC,
                    KIND_WRAP_EPHEMERAL,
                    crate::contextvm::KIND_WRAP_STORED,
                ]),
                tags,
                since: Some(since),
                ..Default::default()
            };
            let peers = self.pool.peers_for(&self.relays).await;
            let (tx, rx) = mpsc::unbounded_channel();
            let seen = Arc::new(Mutex::new(HashSet::new()));
            for peer in peers {
                let mut sub = peer.subscribe(vec![filter.clone()]);
                let tx_c = tx.clone();
                let seen_c = seen.clone();
                tokio::spawn(async move {
                    while let Some(item) = sub.recv().await {
                        match item {
                            SubscriptionItem::Event(ev) => {
                                if ev.verify().is_err() {
                                    continue;
                                }
                                let fresh = {
                                    let mut guard = seen_c.lock().await;
                                    guard.insert(ev.id.clone())
                                };
                                if fresh && tx_c.send(TransportEvent::Event(ev)).is_err() {
                                    break;
                                }
                            }
                            SubscriptionItem::Closed(msg) => {
                                let _ = tx_c.send(TransportEvent::Closed(msg));
                                break;
                            }
                            SubscriptionItem::Eose => {
                                let _ = tx_c.send(TransportEvent::Eose);
                            }
                        }
                    }
                });
            }
            rx
        })
    }
}

enum DispatchTarget {
    Call {
        tx: oneshot::Sender<Result<Value, ContextVmError>>,
    },
    Stream {
        tx: mpsc::UnboundedSender<InboundStreamMsg>,
    },
}

#[derive(Debug)]
enum InboundStreamMsg {
    Notification { params: Value },
    Result(Result<Value, ContextVmError>),
}

struct SharedState {
    pending_by_event_id: HashMap<String, DispatchTarget>,
    event_aliases: HashMap<String, String>,
    pending_by_rpc_id: HashMap<String, String>,
    receiver: OversizedReceiver,
    sub_restarts: u64,
}

impl SharedState {
    fn resolve_event_key(&self, eid: &str) -> Option<String> {
        if self.pending_by_event_id.contains_key(eid) {
            return Some(eid.to_string());
        }
        self.event_aliases.get(eid).cloned()
    }
}

/// What a coordinator says about itself on its answers, per CEP-35: the
/// first direct server-to-client message of a session replays these tags,
/// and any later answer may carry them again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoordinatorServerInfo {
    pub name: Option<String>,
    pub about: Option<String>,
    pub website: Option<String>,
    pub picture: Option<String>,
}

#[derive(Clone)]
pub struct ContextVmClient {
    pub coordinator_pubkey: String,
    pub signer: AccountSigner,
    transport: Arc<dyn ContextVmTransport>,
    config: ContextVmConfig,
    seq: Arc<AtomicU64>,
    state: Arc<Mutex<SharedState>>,
    capabilities_ro: Arc<RwLock<HashSet<String>>>,
    started_sub: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    /// Whether the subscription that answers arrive on is up. It is set
    /// with `send_replace` and never `send`: nothing listens to this
    /// channel between two calls, and `send` keeps no value that nobody is
    /// there to hear. A subscription that came up before the first caller
    /// began to listen then stayed "not up" for good, and every call after
    /// it waited out [`SUBSCRIBED_WAIT`]; one that was restarted stayed
    /// "up" while it was not.
    subscribed_tx: Arc<watch::Sender<bool>>,
    /// The coordinator's self-description harvested from answer tags;
    /// watchers are told when a tag changes it.
    server_info_tx: Arc<watch::Sender<CoordinatorServerInfo>>,
}

/// How long a call waits for the subscription to come up before it goes
/// ahead without knowing.
const SUBSCRIBED_WAIT: Duration = Duration::from_secs(3);

impl ContextVmClient {
    pub fn new(
        coordinator_pubkey: impl Into<String>,
        keys: Arc<NostrKeys>,
        transport: Arc<dyn ContextVmTransport>,
        config: ContextVmConfig,
    ) -> Self {
        Self::with_signer(
            coordinator_pubkey,
            AccountSigner::from(keys),
            transport,
            config,
        )
    }

    pub fn with_signer(
        coordinator_pubkey: impl Into<String>,
        signer: AccountSigner,
        transport: Arc<dyn ContextVmTransport>,
        config: ContextVmConfig,
    ) -> Self {
        let (subscribed_tx, _) = watch::channel(false);
        let (server_info_tx, _) = watch::channel(CoordinatorServerInfo::default());
        Self {
            coordinator_pubkey: coordinator_pubkey.into().trim().to_ascii_lowercase(),
            signer,
            transport,
            config,
            seq: Arc::new(AtomicU64::new(1)),
            state: Arc::new(Mutex::new(SharedState {
                pending_by_event_id: HashMap::new(),
                event_aliases: HashMap::new(),
                pending_by_rpc_id: HashMap::new(),
                receiver: OversizedReceiver::default(),
                sub_restarts: 0,
            })),
            capabilities_ro: Arc::new(RwLock::new(HashSet::new())),
            started_sub: Arc::new(Mutex::new(None)),
            subscribed_tx: Arc::new(subscribed_tx),
            server_info_tx: Arc::new(server_info_tx),
        }
    }

    pub async fn server_capabilities(&self) -> HashSet<String> {
        self.capabilities_ro.read().await.clone()
    }

    /// The coordinator's self-description learned so far.
    pub fn server_info(&self) -> CoordinatorServerInfo {
        self.server_info_tx.borrow().clone()
    }

    /// Changes to the coordinator's self-description as answers come in.
    pub fn server_info_rx(&self) -> watch::Receiver<CoordinatorServerInfo> {
        self.server_info_tx.subscribe()
    }

    pub async fn subscription_restarts(&self) -> u64 {
        self.state.lock().await.sub_restarts
    }

    pub async fn shutdown(&self) {
        if let Some(handle) = self.started_sub.lock().await.take() {
            handle.abort();
        }
        self.subscribed_tx.send_replace(false);
        let mut st = self.state.lock().await;
        st.pending_by_event_id.clear();
        st.event_aliases.clear();
        st.pending_by_rpc_id.clear();
    }

    async fn ensure_subscribed(&self) {
        {
            let mut guard = self.started_sub.lock().await;
            if guard.as_ref().is_none_or(|h| h.is_finished()) {
                self.subscribed_tx.send_replace(false);
                let client = self.clone();
                let handle = tokio::spawn(async move {
                    client.run_inbound_loop().await;
                });
                *guard = Some(handle);
            }
        }
        let mut rx = self.subscribed_tx.subscribe();
        if !*rx.borrow() {
            let _ = tokio::time::timeout(SUBSCRIBED_WAIT, rx.wait_for(|ready| *ready)).await;
        }
    }

    async fn run_inbound_loop(self) {
        let mut first = true;
        loop {
            self.subscribed_tx.send_replace(false);
            let since = now_unix_secs() - 60;
            let mut rx = self
                .transport
                .subscribe_to(self.signer.pubkey_hex(), since)
                .await;
            if !first {
                let mut st = self.state.lock().await;
                st.sub_restarts += 1;
            }
            first = false;
            while let Some(msg) = rx.recv().await {
                match msg {
                    TransportEvent::Event(ev) => self.on_inbound_event(ev).await,
                    TransportEvent::Eose => {
                        self.subscribed_tx.send_replace(true);
                    }
                    TransportEvent::Closed(_) => break,
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn on_inbound_event(&self, outer: NostrEvent) {
        let was_wrapped = is_wrap_kind(outer.kind);
        let inner = if was_wrapped {
            let Some(u) = giftwrap::unwrap_event_with_signer(&outer, &self.signer).await else {
                return;
            };
            u.inner
        } else if outer.kind == KIND_RPC {
            outer
        } else {
            return;
        };

        if !inner.pubkey.eq_ignore_ascii_case(&self.coordinator_pubkey) {
            return;
        }
        if !was_wrapped
            && !inner
                .tags
                .iter()
                .any(|t| t.len() >= 2 && t[0] == "p" && t[1] == self.signer.pubkey_hex())
        {
            return;
        }

        // Record advertised capability tags from the coordinator
        let mut new_caps = Vec::new();
        for t in &inner.tags {
            if let Some(name) = t.first()
                && name.starts_with("support_")
            {
                new_caps.push(name.clone());
            }
        }
        if !new_caps.is_empty() {
            let mut ro = self.capabilities_ro.write().await;
            for c in &new_caps {
                ro.insert(c.clone());
            }
        }

        // CEP-35: the coordinator's answers carry its self-description tags;
        // a tag that arrives replaces the field, a missing one keeps it.
        self.server_info_tx.send_if_modified(|info| {
            let mut touched = false;
            for t in &inner.tags {
                let [k, v, ..] = t.as_slice() else {
                    continue;
                };
                if v.is_empty() {
                    continue;
                }
                let field = match k.as_str() {
                    "name" => &mut info.name,
                    "about" => &mut info.about,
                    "website" => &mut info.website,
                    "picture" => &mut info.picture,
                    _ => continue,
                };
                if field.as_deref() != Some(v.as_str()) {
                    *field = Some(v.clone());
                    touched = true;
                }
            }
            touched
        });

        let Ok(body) = serde_json::from_str::<Value>(&inner.content) else {
            return;
        };
        let req_event_id_opt = inner.first_tag_value("e").map(str::to_string);

        // Progress notification (CEP-22 or CEP-41)
        if body.get("method").and_then(Value::as_str) == Some("notifications/progress") {
            let Some(params) = body.get("params") else {
                return;
            };
            let is_oversized = params
                .get("cvm")
                .and_then(|c| c.get("type"))
                .and_then(Value::as_str)
                == Some("oversized-transfer");
            if is_oversized {
                let mut st = self.state.lock().await;
                let now_ms = now_unix_millis();
                match st.receiver.on_frame(&inner.pubkey, params, now_ms) {
                    ReceiverOutcome::Completed { payload, .. } => {
                        drop(st);
                        if let Ok(full_body) = serde_json::from_str::<Value>(&payload) {
                            self.dispatch_rpc_response(req_event_id_opt.as_deref(), full_body)
                                .await;
                        }
                    }
                    ReceiverOutcome::Failed { reason, .. } => {
                        if let Some(req_ev_id) = &req_event_id_opt
                            && let Some(DispatchTarget::Call { tx }) =
                                st.pending_by_event_id.remove(req_ev_id)
                        {
                            let _ = tx.send(Err(ContextVmError::Protocol(reason)));
                        }
                    }
                    _ => {}
                }
                return;
            }

            // CEP-41 stream frame or non-oversized progress notification
            let rpc_id = params
                .get("progressToken")
                .and_then(Value::as_str)
                .map(str::to_string);
            let st = self.state.lock().await;
            let resolved_ev = req_event_id_opt
                .as_ref()
                .and_then(|eid| st.resolve_event_key(eid))
                .or_else(|| {
                    rpc_id
                        .as_ref()
                        .and_then(|id| st.pending_by_rpc_id.get(id).cloned())
                });
            if let Some(k) = resolved_ev
                && let Some(DispatchTarget::Stream { tx }) = st.pending_by_event_id.get(&k)
            {
                let _ = tx.send(InboundStreamMsg::Notification {
                    params: params.clone(),
                });
            }
            return;
        }

        self.dispatch_rpc_response(req_event_id_opt.as_deref(), body)
            .await;
    }

    async fn dispatch_rpc_response(&self, req_event_id: Option<&str>, body: Value) {
        let rpc_id = body
            .get("id")
            .and_then(|v| v.as_str().map(str::to_string))
            .or_else(|| {
                body.get("id")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
            });
        let parsed_res = parse_rpc_body(&body);

        let mut st = self.state.lock().await;
        let key = req_event_id
            .and_then(|eid| st.resolve_event_key(eid))
            .or_else(|| {
                rpc_id
                    .as_ref()
                    .and_then(|id| st.pending_by_rpc_id.get(id).cloned())
            });
        let Some(key) = key else {
            return;
        };
        if let Some(DispatchTarget::Stream { tx }) = st.pending_by_event_id.get(&key) {
            let _ = tx.send(InboundStreamMsg::Result(parsed_res));
            return;
        }
        if let Some(id) = rpc_id {
            st.pending_by_rpc_id.remove(&id);
        }
        st.event_aliases.retain(|_, v| v != &key);
        if let Some(DispatchTarget::Call { tx }) = st.pending_by_event_id.remove(&key) {
            let _ = tx.send(parsed_res);
        }
    }

    fn next_rpc_id(&self) -> String {
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        let ms = now_unix_millis();
        format!("cvm-{ms}-{n}")
    }

    async fn build_request_event(&self, content: String) -> Result<NostrEvent, ContextVmError> {
        let mut tags = Vec::with_capacity(6);
        tags.push(vec!["p".into(), self.coordinator_pubkey.clone()]);
        tags.extend(default_capability_tags());
        tags.push(vec!["alt".into(), SIGNING_ALT.to_string()]);
        self.signer
            .sign_event(now_unix_secs(), KIND_RPC, tags, content)
            .await
            .map_err(|e| ContextVmError::Protocol(format!("sign failed: {e}")))
    }

    async fn publish_event(
        &self,
        inner: &NostrEvent,
        timeout: Duration,
    ) -> Result<(), ContextVmError> {
        let wrap = match self.config.wrap_mode {
            WrapMode::GiftWrap => giftwrap::wrap_event(
                inner,
                &self.coordinator_pubkey,
                KIND_WRAP_EPHEMERAL,
                now_unix_secs(),
            )
            .map_err(ContextVmError::Protocol)?,
            WrapMode::Plain => inner.clone(),
        };
        match self.transport.publish(wrap, timeout).await {
            Ok(()) => Ok(()),
            Err(err) if err.to_ascii_lowercase().contains("ephemeral event expired") => {
                // Re-stamp once and resend
                let resent = match self.config.wrap_mode {
                    WrapMode::GiftWrap => giftwrap::wrap_event(
                        inner,
                        &self.coordinator_pubkey,
                        KIND_WRAP_EPHEMERAL,
                        now_unix_secs(),
                    )
                    .map_err(ContextVmError::Protocol)?,
                    WrapMode::Plain => self.build_request_event(inner.content.clone()).await?,
                };
                self.transport
                    .publish(resent, timeout)
                    .await
                    .map_err(ContextVmError::Transport)
            }
            Err(err) => Err(ContextVmError::Transport(err)),
        }
    }

    pub async fn call(
        &self,
        tool: &str,
        arguments: Value,
        opts: Option<CallOptions>,
    ) -> Result<Value, ContextVmError> {
        let opts = opts.unwrap_or_else(|| CallOptions::from_config(&self.config, true));
        self.ensure_subscribed().await;

        let mut last_err = ContextVmError::Timeout;
        for attempt in 0..=opts.retries {
            match self.call_once(tool, &arguments, opts.timeout).await {
                Ok(val) => return Ok(val),
                Err(e @ ContextVmError::ToolError { .. }) => return Err(e),
                Err(e @ ContextVmError::Transport(_)) if attempt == opts.retries => return Err(e),
                Err(e) => {
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    async fn call_once(
        &self,
        tool: &str,
        arguments: &Value,
        timeout: Duration,
    ) -> Result<Value, ContextVmError> {
        let rpc_id = self.next_rpc_id();
        let req_json = jsonrpc_tools_call(&rpc_id, tool, arguments.clone(), Some(&rpc_id));

        let (rx, primary_ev_id) = if req_json.len() > cep22::OVERSIZED_THRESHOLD {
            let frames = cep22::build_frames(&req_json, json!(rpc_id));
            let mut first_ev: Option<NostrEvent> = None;
            let mut rest_evs = Vec::with_capacity(frames.len().saturating_sub(1));
            for f in frames {
                let ev = self
                    .build_request_event(jsonrpc_progress_notification(f))
                    .await?;
                if first_ev.is_none() {
                    first_ev = Some(ev);
                } else {
                    rest_evs.push(ev);
                }
            }
            let primary = first_ev.expect("start frame present");
            let primary_id = primary.id.clone();
            let (tx, rx) = oneshot::channel();
            {
                let mut st = self.state.lock().await;
                st.pending_by_event_id
                    .insert(primary_id.clone(), DispatchTarget::Call { tx });
                for ev in &rest_evs {
                    st.event_aliases.insert(ev.id.clone(), primary_id.clone());
                }
                st.pending_by_rpc_id
                    .insert(rpc_id.clone(), primary_id.clone());
            }
            self.publish_or_cleanup(&primary, &rpc_id, &primary_id, timeout)
                .await?;
            for ev in rest_evs {
                if let Err(e) = self.publish_event(&ev, timeout).await {
                    let mut st = self.state.lock().await;
                    st.pending_by_event_id.remove(&primary_id);
                    st.event_aliases.retain(|_, v| v != &primary_id);
                    st.pending_by_rpc_id.remove(&rpc_id);
                    return Err(e);
                }
            }
            (rx, primary_id)
        } else {
            let ev = self.build_request_event(req_json).await?;
            let ev_id = ev.id.clone();
            let (tx, rx) = oneshot::channel();
            {
                let mut st = self.state.lock().await;
                st.pending_by_event_id
                    .insert(ev_id.clone(), DispatchTarget::Call { tx });
                st.pending_by_rpc_id.insert(rpc_id.clone(), ev_id.clone());
            }
            self.publish_or_cleanup(&ev, &rpc_id, &ev_id, timeout)
                .await?;
            (rx, ev_id)
        };

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(ContextVmError::Protocol("response channel closed".into())),
            Err(_) => {
                let mut st = self.state.lock().await;
                st.pending_by_event_id.remove(&primary_ev_id);
                st.pending_by_rpc_id.remove(&rpc_id);
                Err(ContextVmError::Timeout)
            }
        }
    }

    async fn publish_or_cleanup(
        &self,
        ev: &NostrEvent,
        rpc_id: &str,
        ev_id: &str,
        timeout: Duration,
    ) -> Result<(), ContextVmError> {
        // Notice publish_event may race with a fast reply (replyIsNotHeldBehindThePublish!):
        // run publish and reply arrival awareness cleanly, only cleaning up on publish error.
        if let Err(e) = self.publish_event(ev, timeout).await {
            let mut st = self.state.lock().await;
            st.pending_by_event_id.remove(ev_id);
            st.pending_by_rpc_id.remove(rpc_id);
            return Err(e);
        }
        Ok(())
    }

    /// Opens a CEP-41 `open-stream` tool call with ordered `chunkIndex` delivery and keepalive ping/pong.
    pub async fn stream(
        &self,
        tool: &str,
        arguments: Value,
    ) -> Result<StreamHandle, ContextVmError> {
        self.ensure_subscribed().await;
        let rpc_id = self.next_rpc_id();
        let req_json = jsonrpc_tools_call(&rpc_id, tool, arguments, Some(&rpc_id));
        let ev = self.build_request_event(req_json).await?;
        let ev_id = ev.id.clone();

        let (in_tx, mut in_rx) = mpsc::unbounded_channel();
        {
            let mut st = self.state.lock().await;
            st.pending_by_event_id
                .insert(ev_id.clone(), DispatchTarget::Stream { tx: in_tx });
            st.pending_by_rpc_id.insert(rpc_id.clone(), ev_id.clone());
        }

        self.publish_or_cleanup(&ev, &rpc_id, &ev_id, self.config.request_timeout)
            .await?;

        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (abort_tx, mut abort_rx) = mpsc::unbounded_channel::<String>();
        let client = self.clone();
        let start_timeout = self.config.stream_start_timeout;
        let gap_timeout = self.config.stream_gap_timeout;

        tokio::spawn(async move {
            const STREAM_IDLE_PING: Duration = Duration::from_secs(30);
            const STREAM_PONG_TIMEOUT: Duration = Duration::from_secs(20);

            let mut started = false;
            let mut next_chunk_index: i64 = 0;
            let mut buffered: BTreeMap<i64, String> = BTreeMap::new();
            let mut close_last_index: Option<Option<i64>> = None;
            let mut final_result: Option<Result<Value, ContextVmError>> = None;
            let mut pending_probe: Option<String> = None;
            let mut probe_nonce_seq: u64 = 0;
            let mut outbound_progress: i64 = 0;

            let emit_ready_chunks = |next_idx: &mut i64, buf: &mut BTreeMap<i64, String>| -> bool {
                while let Some(data) = buf.remove(next_idx) {
                    if out_tx
                        .send(StreamItem::Chunk {
                            index: *next_idx,
                            data,
                        })
                        .is_err()
                    {
                        return false;
                    }
                    *next_idx += 1;
                }
                true
            };

            loop {
                // Check if stream has flushed all chunks up to `close_last_index`
                if let Some(last_idx_opt) = close_last_index {
                    let all_delivered = match last_idx_opt {
                        None => true,
                        Some(last) => next_chunk_index > last,
                    };
                    if all_delivered {
                        let _ = out_tx.send(StreamItem::Closed);
                        if let Some(res) = final_result.take() {
                            match res {
                                Ok(v) => {
                                    let _ = out_tx.send(StreamItem::Result(v));
                                }
                                Err(e) => {
                                    let _ = out_tx.send(StreamItem::Error(e.to_string()));
                                }
                            }
                            break;
                        }
                        close_last_index = None;
                    }
                }

                let wait_dur = if !started {
                    start_timeout
                } else if !buffered.is_empty() || final_result.is_some() {
                    gap_timeout
                } else if pending_probe.is_some() {
                    STREAM_PONG_TIMEOUT
                } else {
                    STREAM_IDLE_PING
                };

                tokio::select! {
                    Some(reason) = abort_rx.recv() => {
                        outbound_progress += 1;
                        let abort_params = json!({
                            "progressToken": rpc_id,
                            "progress": outbound_progress,
                            "cvm": { "type": "open-stream", "frameType": "abort", "reason": reason }
                        });
                        if let Ok(a_ev) = client.build_request_event(jsonrpc_progress_notification(abort_params)).await {
                            let _ = client.publish_event(&a_ev, Duration::from_secs(5)).await;
                        }
                        let _ = out_tx.send(StreamItem::Error(format!("Stream aborted: {reason}")));
                        break;
                    }
                    msg = tokio::time::timeout(wait_dur, in_rx.recv()) => {
                        match msg {
                            Err(_) => {
                                if started && buffered.is_empty() && final_result.is_none() && pending_probe.is_none() {
                                    probe_nonce_seq = probe_nonce_seq.wrapping_add(1);
                                    let nonce = format!("{rpc_id}-probe-{probe_nonce_seq}");
                                    outbound_progress += 1;
                                    let ping_params = json!({
                                        "progressToken": rpc_id,
                                        "progress": outbound_progress,
                                        "cvm": { "type": "open-stream", "frameType": "ping", "nonce": nonce }
                                    });
                                    if let Ok(p_ev) = client.build_request_event(jsonrpc_progress_notification(ping_params)).await
                                        && client.publish_event(&p_ev, Duration::from_secs(5)).await.is_ok()
                                    {
                                        pending_probe = Some(nonce);
                                        continue;
                                    }
                                    let _ = out_tx.send(StreamItem::Error("stream keepalive ping failed".to_string()));
                                    break;
                                }
                                let err_msg = if !started {
                                    "no start frame from coordinator".to_string()
                                } else if pending_probe.is_some() {
                                    "stream keepalive pong timed out".to_string()
                                } else {
                                    format!("missing chunk {next_chunk_index} timed out")
                                };
                                let _ = out_tx.send(StreamItem::Error(err_msg));
                                break;
                            }
                            Ok(None) => break,
                            Ok(Some(InboundStreamMsg::Result(res))) => {
                                started = true;
                                pending_probe = None;
                                match res {
                                    Ok(val) => {
                                        final_result = Some(Ok(val));
                                        if close_last_index.is_some() {
                                            // Will deliver after pending chunks drain; wait if gap exists
                                            let no_more_chunks = matches!(close_last_index, Some(None))
                                                || matches!(close_last_index, Some(Some(last)) if next_chunk_index > last);
                                            if no_more_chunks {
                                                let _ = out_tx.send(StreamItem::Result(final_result.take().unwrap().unwrap()));
                                                break;
                                            }
                                        } else if buffered.is_empty() {
                                            let _ = out_tx.send(StreamItem::Result(final_result.take().unwrap().unwrap()));
                                            break;
                                        }
                                    }
                                    Err(e) => {
                                        let _ = out_tx.send(StreamItem::Error(e.to_string()));
                                        break;
                                    }
                                }
                            }
                            Ok(Some(InboundStreamMsg::Notification { params })) => {
                                let Some(cvm) = params.get("cvm").and_then(Value::as_object) else {
                                    continue;
                                };
                                if cvm.get("type").and_then(Value::as_str) != Some("open-stream") {
                                    continue;
                                }
                                match cvm.get("frameType").and_then(Value::as_str) {
                                    Some("start") => {
                                        started = true;
                                        pending_probe = None;
                                    }
                                    Some("chunk") => {
                                        started = true;
                                        pending_probe = None;
                                        let idx = cvm.get("chunkIndex").and_then(Value::as_i64).unwrap_or(next_chunk_index);
                                        let data = cvm.get("data").and_then(Value::as_str).unwrap_or("").to_string();
                                        buffered.insert(idx, data);
                                        if !emit_ready_chunks(&mut next_chunk_index, &mut buffered) {
                                            break;
                                        }
                                    }
                                    Some("ping") => {
                                        started = true;
                                        if let Some(nonce) = cvm.get("nonce").and_then(Value::as_str) {
                                            outbound_progress += 1;
                                            let pong_params = json!({
                                                "progressToken": rpc_id,
                                                "progress": outbound_progress,
                                                "cvm": { "type": "open-stream", "frameType": "pong", "nonce": nonce }
                                            });
                                            if let Ok(p_ev) = client.build_request_event(jsonrpc_progress_notification(pong_params)).await {
                                                let _ = client.publish_event(&p_ev, Duration::from_secs(5)).await;
                                            }
                                        }
                                    }
                                    Some("pong") => {
                                        started = true;
                                        let pong_nonce = cvm.get("nonce").and_then(Value::as_str);
                                        if pending_probe.is_none() || pong_nonce == pending_probe.as_deref() {
                                            pending_probe = None;
                                        }
                                    }
                                    Some("close") => {
                                        started = true;
                                        pending_probe = None;
                                        let last_idx = cvm.get("lastChunkIndex").and_then(Value::as_i64);
                                        close_last_index = Some(last_idx);
                                    }
                                    Some("abort") => {
                                        let reason = cvm.get("reason").and_then(Value::as_str).unwrap_or("aborted by coordinator");
                                        let _ = out_tx.send(StreamItem::Error(format!("Stream aborted: {reason}")));
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }

            let mut st = client.state.lock().await;
            st.pending_by_event_id.remove(&ev_id);
            st.pending_by_rpc_id.remove(&rpc_id);
            st.event_aliases.retain(|_, v| v != &ev_id);
        });

        Ok(StreamHandle {
            items: out_rx,
            abort_tx,
        })
    }
}

fn parse_rpc_body(body: &Value) -> Result<Value, ContextVmError> {
    if let Some(err) = body.get("error").and_then(Value::as_object) {
        let code = err.get("code").and_then(Value::as_i64);
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("RPC error")
            .to_string();
        return Err(ContextVmError::ToolError { code, message });
    }
    let Some(res) = body.get("result").and_then(Value::as_object) else {
        return Err(ContextVmError::Protocol("missing JSON-RPC result".into()));
    };
    if res.get("isError").and_then(Value::as_bool) == Some(true) {
        let text = res
            .get("content")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|v| v.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("tool error")
            .to_string();
        return Err(ContextVmError::ToolError {
            code: None,
            message: text,
        });
    }
    if let Some(structured) = res.get("structuredContent") {
        return Ok(structured.clone());
    }
    if let Some(text) = res
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|v| v.get("text"))
        .and_then(Value::as_str)
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
    {
        return Ok(parsed);
    }
    Ok(Value::Object(res.clone()))
}

pub mod test_support {
    use super::*;
    use crate::contextvm::cep22::StrictOversizedReceiver;
    use crate::contextvm::contracts::tools;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    use std::sync::atomic::AtomicBool;
    use tokio::sync::broadcast;

    /// In-memory pub/sub relay matching `FakeRelay.kt` semantics for tests.
    pub struct InMemoryRelay {
        tx: broadcast::Sender<NostrEvent>,
        pub published: Mutex<Vec<NostrEvent>>,
    }

    impl Default for InMemoryRelay {
        fn default() -> Self {
            Self::new()
        }
    }

    impl InMemoryRelay {
        pub fn new() -> Self {
            let (tx, _) = broadcast::channel(512);
            Self {
                tx,
                published: Mutex::new(Vec::new()),
            }
        }

        pub fn deliver(&self, ev: NostrEvent) {
            let _ = self.tx.send(ev);
        }

        pub fn subscribe_all(&self) -> broadcast::Receiver<NostrEvent> {
            self.tx.subscribe()
        }
    }

    impl ContextVmTransport for InMemoryRelay {
        fn publish(
            &self,
            event: NostrEvent,
            _timeout: Duration,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
            Box::pin(async move {
                self.published.lock().await.push(event.clone());
                let _ = self.tx.send(event);
                Ok(())
            })
        }

        fn subscribe_to(
            &self,
            recipient_pubkey: &str,
            since: i64,
        ) -> Pin<Box<dyn Future<Output = mpsc::UnboundedReceiver<TransportEvent>> + Send + '_>>
        {
            let pk = recipient_pubkey.to_string();
            let mut rx_b = self.tx.subscribe();
            Box::pin(async move {
                let (tx, rx) = mpsc::unbounded_channel();
                let _ = tx.send(TransportEvent::Eose);
                tokio::spawn(async move {
                    while let Ok(ev) = rx_b.recv().await {
                        if ev.created_at >= since
                            && ev
                                .tags
                                .iter()
                                .any(|t| t.len() >= 2 && t[0] == "p" && t[1] == pk)
                            && tx.send(TransportEvent::Event(ev)).is_err()
                        {
                            break;
                        }
                    }
                });
                rx
            })
        }
    }

    /// The position a fake coordinator's cursor (`at:<n>`) stands for; the
    /// start when there is none.
    fn position_of(cursor: Option<&Value>) -> usize {
        cursor
            .and_then(Value::as_str)
            .and_then(|cursor| cursor.strip_prefix("at:"))
            .and_then(|position| position.parse().ok())
            .unwrap_or(0)
    }

    /// Minimal in-memory Cordn + built-in tool test coordinator for ContextVM & E2E suites.
    pub struct FakeCordnServer {
        pub keys: Arc<NostrKeys>,
        pub key_packages: Mutex<Vec<KpRecord>>,
        pub welcomes: Mutex<Vec<WelcomeRecordStored>>,
        pub joins: Mutex<Vec<JoinRecordStored>>,
        pub messages: Mutex<HashMap<String, Vec<MsgRecordStored>>>,
        pub stream_subscribers:
            Mutex<Vec<(HashSet<String>, mpsc::UnboundedSender<MsgRecordStored>)>>,
        pub seen_rpc_ids: Mutex<Vec<String>>,
        pub flaky_calls: AtomicU64,
        /// The most records one page holds, as the reference coordinator's
        /// 500. At 0 this is a coordinator from before bounded pages: it
        /// ignores `limit` and answers with everything at once.
        pub page_cap: AtomicU64,
        /// The most acknowledgements one request may carry.
        pub max_acks: AtomicU64,
        /// The most groups one request may name.
        pub max_groups: AtomicU64,
        /// Makes every page name its own request as the one to follow, as a
        /// broken coordinator might.
        pub repeat_pages: AtomicBool,
        /// Every tool call received, with its arguments, in order.
        pub calls: Mutex<Vec<(String, Value)>>,
        /// How `msg_post` behaves; see [`PostFault`].
        pub post_fault: Mutex<PostFault>,
        /// Refuses every read of messages.
        pub refuse_reads: AtomicBool,
        /// Refuses to keep a welcome, as when the connection drops between
        /// a commit landing and its invitation going out.
        pub refuse_welcomes: AtomicBool,
        /// Sets `refuse_reads` as soon as a post has been handled, so that
        /// the sender cannot read the stream to see what became of it.
        pub blind_after_post: AtomicBool,
        /// Posts taken while [`PostFault::Held`] was set. They go into the
        /// stream ahead of the next post that is kept, as a post by another
        /// member that reached the coordinator first.
        pub held_posts: Mutex<Vec<(String, String)>>,
    }

    /// What goes wrong with a post to a fake coordinator.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum PostFault {
        /// Nothing: the post is kept and answered.
        #[default]
        None,
        /// The post is refused and not kept.
        Refused,
        /// The post is kept, and the answer says it failed: all the sender
        /// knows is that it does not know.
        AnswerLost,
        /// The post is refused for now and kept aside; see `held_posts`.
        Held,
    }

    #[derive(Clone)]
    pub struct KpRecord {
        pub pk: String,
        pub kp_ref: String,
        pub kp_64: String,
        pub last_resort: bool,
        pub at: i64,
        pub event_json: String,
    }

    #[derive(Clone)]
    pub struct WelcomeRecordStored {
        pub target_pk: String,
        pub kp_ref: String,
        pub welcome_64: String,
        pub at: i64,
        pub after: Option<i64>,
    }

    #[derive(Clone)]
    pub struct JoinRecordStored {
        pub gid: String,
        pub pk: String,
        pub kp_ref: String,
        pub at: i64,
    }

    #[derive(Clone)]
    pub struct MsgRecordStored {
        pub cursor: i64,
        pub gid: String,
        pub msg_64: String,
        pub at: i64,
    }

    impl FakeCordnServer {
        pub fn start(relay: Arc<InMemoryRelay>) -> Arc<Self> {
            // Reads the package as the reference coordinator does, so
            // that a last-resort one is kept when taken and replaces the
            // account's earlier one when published.
            Self::start_with_detector(
                relay,
                Arc::new(|kp_64| {
                    B64.decode(kp_64)
                        .ok()
                        .and_then(|bytes| crate::mls::codecs::inspect_key_package(&bytes).ok())
                        .is_some_and(|info| info.is_last_resort)
                }),
            )
        }

        pub fn start_with_detector(
            relay: Arc<InMemoryRelay>,
            is_last_resort: Arc<dyn Fn(&str) -> bool + Send + Sync>,
        ) -> Arc<Self> {
            let keys = Arc::new(NostrKeys::generate());
            let server = Arc::new(Self {
                keys,
                key_packages: Mutex::new(Vec::new()),
                welcomes: Mutex::new(Vec::new()),
                joins: Mutex::new(Vec::new()),
                messages: Mutex::new(HashMap::new()),
                stream_subscribers: Mutex::new(Vec::new()),
                seen_rpc_ids: Mutex::new(Vec::new()),
                flaky_calls: AtomicU64::new(0),
                page_cap: AtomicU64::new(500),
                max_acks: AtomicU64::new(500),
                max_groups: AtomicU64::new(500),
                repeat_pages: AtomicBool::new(false),
                calls: Mutex::new(Vec::new()),
                post_fault: Mutex::new(PostFault::None),
                refuse_reads: AtomicBool::new(false),
                refuse_welcomes: AtomicBool::new(false),
                blind_after_post: AtomicBool::new(false),
                held_posts: Mutex::new(Vec::new()),
            });
            let srv = server.clone();
            let mut rx = relay.subscribe_all();
            tokio::spawn(async move {
                let mut oversized = StrictOversizedReceiver::new(8 * 1024 * 1024, 300_000);
                while let Ok(outer) = rx.recv().await {
                    if outer.pubkey == srv.keys.public_key_hex() {
                        continue;
                    }
                    let (inner, wrap_kind) = if is_wrap_kind(outer.kind) {
                        let Some(u) = giftwrap::unwrap_event(&outer, &srv.keys) else {
                            continue;
                        };
                        (u.inner, Some(u.wrap_kind))
                    } else {
                        (outer, None)
                    };
                    if !inner
                        .tags
                        .iter()
                        .any(|t| t.len() >= 2 && t[0] == "p" && t[1] == srv.keys.public_key_hex())
                    {
                        continue;
                    }
                    let Ok(body) = serde_json::from_str::<Value>(&inner.content) else {
                        continue;
                    };
                    if body.get("method").and_then(Value::as_str) == Some("notifications/progress")
                    {
                        if let Some(params) = body.get("params")
                            && let ReceiverOutcome::Completed { payload, .. } =
                                oversized.on_frame(&inner.pubkey, params, now_unix_millis())
                            && let Ok(full_req) = serde_json::from_str::<Value>(&payload)
                        {
                            srv.handle_request(
                                &relay,
                                &inner,
                                wrap_kind,
                                &full_req,
                                &is_last_resort,
                            )
                            .await;
                        }
                        continue;
                    }
                    srv.handle_request(&relay, &inner, wrap_kind, &body, &is_last_resort)
                        .await;
                }
            });
            server
        }

        /// The calls made to `tool` so far, each with its arguments.
        pub async fn calls_to(&self, tool: &str) -> Vec<Value> {
            self.calls
                .lock()
                .await
                .iter()
                .filter(|(name, _)| name == tool)
                .map(|(_, args)| args.clone())
                .collect()
        }

        /// Puts `msg_64` at the end of the group's stream as if a member had
        /// posted it, and gives its cursor: for bytes no member could open.
        pub async fn post_raw(&self, gid: &str, msg_64: &str) -> i64 {
            self.keep_post(gid.to_string(), msg_64.to_string())
                .await
                .cursor
        }

        /// Puts a post at the end of its group's stream and tells whoever
        /// follows the group.
        async fn keep_post(&self, gid: String, msg_64: String) -> MsgRecordStored {
            let rec = {
                let mut msgs = self.messages.lock().await;
                let list = msgs.entry(gid.clone()).or_default();
                let cursor = list.last().map(|m| m.cursor + 1).unwrap_or(1);
                let r = MsgRecordStored {
                    cursor,
                    gid,
                    msg_64,
                    at: now_unix_millis(),
                };
                list.push(r.clone());
                r
            };
            let mut subs = self.stream_subscribers.lock().await;
            subs.retain(|(gids, ch)| {
                if gids.contains(&rec.gid) {
                    ch.send(rec.clone()).is_ok()
                } else {
                    !ch.is_closed()
                }
            });
            rec
        }

        /// How many records a request's page holds: its `limit` under this
        /// coordinator's cap, or `None` for a read with no bound.
        fn page_size(&self, args: &Value) -> Option<usize> {
            let cap = self.page_cap.load(Ordering::Relaxed) as usize;
            let limit = args.get("limit").and_then(Value::as_u64)? as usize;
            (cap > 0).then(|| limit.clamp(1, cap))
        }

        /// Why a paged request is refused, if it is: the rules of spec/00
        /// section 5.1 a client can break.
        fn refusal(&self, args: &Value) -> Option<&'static str> {
            let consumed = args.get("consumed").and_then(Value::as_array);
            if consumed
                .is_some_and(|acks| acks.len() as u64 > self.max_acks.load(Ordering::Relaxed))
            {
                return Some("Too many acks in one request");
            }
            if self.page_cap.load(Ordering::Relaxed) == 0 {
                return None;
            }
            let groups = args.get("groups").and_then(Value::as_array);
            if groups
                .is_some_and(|groups| groups.len() as u64 > self.max_groups.load(Ordering::Relaxed))
            {
                return Some("Too many groups in one request");
            }
            let continued = args.get("cursor").is_some()
                || groups.is_some_and(|groups| {
                    groups
                        .iter()
                        .any(|g| g.get("cursor").is_some() || g.get("before").is_some())
                });
            if continued && args.get("limit").is_none() {
                return Some("cursor requires limit");
            }
            if continued && consumed.is_some() {
                return Some("consumed requires the first page");
            }
            None
        }

        /// One page of a list read in insertion order, and the request for
        /// the page after it. The cursor here is a plain position, which is
        /// enough for a list no test changes between pages.
        fn list_page(
            items: Vec<Value>,
            args: &Value,
            size: Option<usize>,
        ) -> (Vec<Value>, Option<Value>) {
            let Some(size) = size else {
                return (items, None);
            };
            let from = position_of(args.get("cursor")).min(items.len());
            let to = (from + size).min(items.len());
            let next = (to < items.len()).then(|| {
                let mut next = json!({ "cursor": format!("at:{to}"), "limit": args["limit"] });
                if let Some(search) = args.get("search") {
                    next["search"] = search.clone();
                }
                next
            });
            (items[from..to].to_vec(), next)
        }

        pub(super) async fn send_reply(
            &self,
            relay: &InMemoryRelay,
            request: &NostrEvent,
            wrap_kind: Option<u16>,
            content: String,
        ) {
            let mut tags = vec![
                vec!["p".into(), request.pubkey.clone()],
                vec!["e".into(), request.id.clone()],
                vec!["name".into(), "Fake Coord".into()],
                vec!["picture".into(), "https://coord.example/icon.png".into()],
            ];
            tags.extend(default_capability_tags());
            let inner =
                NostrEvent::build_signed(&self.keys, now_unix_secs(), KIND_RPC, tags, content)
                    .unwrap();
            let outbound = match wrap_kind {
                Some(k) => {
                    giftwrap::wrap_event(&inner, &request.pubkey, k, now_unix_secs()).unwrap()
                }
                None => inner,
            };
            relay.deliver(outbound);
        }

        async fn emit_response(
            &self,
            relay: &InMemoryRelay,
            request: &NostrEvent,
            wrap_kind: Option<u16>,
            token: Option<&str>,
            response: Value,
        ) {
            let serialized = response.to_string();
            if let Some(tok) = token
                && serialized.len() > cep22::OVERSIZED_THRESHOLD
            {
                for f in cep22::build_frames(&serialized, json!(tok)) {
                    self.send_reply(relay, request, wrap_kind, jsonrpc_progress_notification(f))
                        .await;
                }
                return;
            }
            self.send_reply(relay, request, wrap_kind, serialized).await;
        }

        async fn handle_request(
            self: &Arc<Self>,
            relay: &Arc<InMemoryRelay>,
            request: &NostrEvent,
            wrap_kind: Option<u16>,
            body: &Value,
            is_last_resort: &Arc<dyn Fn(&str) -> bool + Send + Sync>,
        ) {
            let id = body
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            self.seen_rpc_ids.lock().await.push(id.clone());
            let params = &body["params"];
            let tool = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = &params["arguments"];
            self.calls
                .lock()
                .await
                .push((tool.to_string(), args.clone()));
            let token = params["_meta"]
                .get("progressToken")
                .and_then(Value::as_str)
                .map(str::to_string);

            let ok = |s: Value| {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "content": [], "structuredContent": s }
                })
            };
            let tool_err = |msg: &str| {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "content": [{ "type": "text", "text": msg }], "isError": true }
                })
            };

            // A page's answer: its records and, when more are left, the
            // request that reads on.
            let repeat = self.repeat_pages.load(Ordering::Relaxed) && args.get("limit").is_some();
            let paged = |mut records: Value, next: Option<Value>| {
                let next = if repeat {
                    let mut again = args.clone();
                    if let Some(again) = again.as_object_mut() {
                        again.remove("consumed");
                    }
                    Some(again)
                } else {
                    next
                };
                if let Some(next) = next {
                    records["next"] = next;
                }
                ok(records)
            };
            let size = self.page_size(args);

            let resp = match tool {
                tools::MSG_FETCH_MANY if self.refuse_reads.load(Ordering::Relaxed) => {
                    tool_err("read refused")
                }
                tools::KP_LIST
                | tools::WELCOME_TAKE
                | tools::JOIN_REQUEST_TAKE_MANY
                | tools::MSG_FETCH_MANY
                | tools::MSG_SUB_MANY
                    if self.refusal(args).is_some() =>
                {
                    tool_err(self.refusal(args).unwrap_or_default())
                }
                "echo" => ok(args.clone()),
                "big" => ok(json!({ "blob": "x".repeat(120_000) })),
                "err" => tool_err("err: boom"),
                "flaky" => {
                    let c = self.flaky_calls.fetch_add(1, Ordering::Relaxed) + 1;
                    if c < 2 {
                        return;
                    }
                    ok(json!({ "attempt": c }))
                }
                "stream" => {
                    let tok = token.clone().unwrap_or_else(|| id.clone());
                    let srv = self.clone();
                    let rel = relay.clone();
                    let req = request.clone();
                    let id_c = id.clone();
                    tokio::spawn(async move {
                        let start = json!({
                            "progressToken": tok, "progress": 1,
                            "cvm": { "type": "open-stream", "frameType": "start" }
                        });
                        srv.send_reply(&rel, &req, wrap_kind, jsonrpc_progress_notification(start))
                            .await;
                        for i in 0..3i64 {
                            let ch = json!({
                                "progressToken": tok, "progress": i + 2,
                                "cvm": { "type": "open-stream", "frameType": "chunk", "chunkIndex": i, "data": format!("{{\"cursor\":{},\"gid\":\"g\",\"msg_64\":\"AA==\",\"at\":{i}}}", i + 1) }
                            });
                            srv.send_reply(
                                &rel,
                                &req,
                                wrap_kind,
                                jsonrpc_progress_notification(ch),
                            )
                            .await;
                        }
                        let close = json!({
                            "progressToken": tok, "progress": 5,
                            "cvm": { "type": "open-stream", "frameType": "close", "lastChunkIndex": 2 }
                        });
                        srv.send_reply(&rel, &req, wrap_kind, jsonrpc_progress_notification(close))
                            .await;
                        let fin = json!({
                            "jsonrpc": "2.0",
                            "id": id_c,
                            "result": { "content": [], "structuredContent": { "subscribed": true, "groups": ["g"] } }
                        });
                        srv.send_reply(&rel, &req, wrap_kind, fin.to_string()).await;
                    });
                    return;
                }
                crate::contextvm::contracts::tools::KP_PUBLISH => {
                    let kp_ref = args["kp_ref"].as_str().unwrap_or("").to_string();
                    let kp_64 = args["kp_64"].as_str().unwrap_or("").to_string();
                    let last_resort = is_last_resort(&kp_64);
                    let at = now_unix_millis();
                    let ev_json = request.serialize_for_client();
                    let mut list = self.key_packages.lock().await;
                    if last_resort {
                        list.retain(|k| !(k.pk == request.pubkey && k.last_resort));
                    }
                    list.push(KpRecord {
                        pk: request.pubkey.clone(),
                        kp_ref: kp_ref.clone(),
                        kp_64,
                        last_resort,
                        at,
                        event_json: ev_json,
                    });
                    ok(json!({ "kp_ref": kp_ref, "last_resort": last_resort, "at": at }))
                }
                crate::contextvm::contracts::tools::KP_LIST => {
                    let list = self.key_packages.lock().await;
                    // `search` came after bounded pages, so a coordinator
                    // from before them ignores it as it ignores `limit`.
                    let wanted: Option<Vec<&str>> = args
                        .get("search")
                        .and_then(Value::as_array)
                        .filter(|_| self.page_cap.load(Ordering::Relaxed) > 0)
                        .map(|pks| pks.iter().filter_map(Value::as_str).collect());
                    let items: Vec<Value> = list
                        .iter()
                        .rev()
                        .filter(|k| {
                            wanted
                                .as_ref()
                                .is_none_or(|pks| pks.contains(&k.pk.as_str()))
                        })
                        .map(|k| {
                            json!({
                                "pk": k.pk, "kp_ref": k.kp_ref, "last_resort": k.last_resort, "at": k.at
                            })
                        })
                        .collect();
                    let (items, next) = Self::list_page(items, args, size);
                    paged(json!({ "keyPackages": items }), next)
                }
                crate::contextvm::contracts::tools::KP_TAKE => {
                    let id_arg = args["id"].as_str().unwrap_or("");
                    let mut list = self.key_packages.lock().await;
                    let idx = list.iter().position(|k| k.kp_ref == id_arg).or_else(|| {
                        list.iter()
                            .position(|k| k.pk == id_arg && !k.last_resort)
                            .or_else(|| list.iter().rposition(|k| k.pk == id_arg))
                    });
                    let picked = idx.map(|i| {
                        if list[i].last_resort {
                            list[i].clone()
                        } else {
                            list.remove(i)
                        }
                    });
                    match picked {
                        None => ok(json!({ "keyPackage": Value::Null })),
                        Some(rec) => {
                            let ev_val: Value =
                                serde_json::from_str(&rec.event_json).unwrap_or(Value::Null);
                            ok(json!({
                                "keyPackage": {
                                    "pk": rec.pk,
                                    "kp_ref": rec.kp_ref,
                                    "last_resort": rec.last_resort,
                                    "at": rec.at,
                                    "event": ev_val
                                }
                            }))
                        }
                    }
                }
                crate::contextvm::contracts::tools::KP_REMOVE => {
                    let refs: Vec<String> = args["kp_refs"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut list = self.key_packages.lock().await;
                    for r in &refs {
                        let Some(k) = list.iter().find(|k| &k.kp_ref == r) else {
                            let err_v = tool_err(&format!("Unknown key package ref: {r}"));
                            self.emit_response(relay, request, wrap_kind, token.as_deref(), err_v)
                                .await;
                            return;
                        };
                        if k.pk != request.pubkey {
                            let err_v = tool_err(&format!("Unauthorized key package ref: {r}"));
                            self.emit_response(relay, request, wrap_kind, token.as_deref(), err_v)
                                .await;
                            return;
                        }
                    }
                    list.retain(|k| !refs.contains(&k.kp_ref));
                    ok(json!({ "kp_refs": refs }))
                }
                crate::contextvm::contracts::tools::WELCOME_STORE
                    if self.refuse_welcomes.load(Ordering::Relaxed) =>
                {
                    tool_err("welcomes are refused")
                }
                crate::contextvm::contracts::tools::WELCOME_STORE => {
                    let at = now_unix_millis();
                    self.welcomes.lock().await.push(WelcomeRecordStored {
                        target_pk: args["target_pk"].as_str().unwrap_or("").to_string(),
                        kp_ref: args["kp_ref"].as_str().unwrap_or("").to_string(),
                        welcome_64: args["welcome_64"].as_str().unwrap_or("").to_string(),
                        at,
                        after: args.get("after").and_then(Value::as_i64),
                    });
                    ok(json!({ "at": at }))
                }
                crate::contextvm::contracts::tools::WELCOME_TAKE => {
                    let mut ws = self.welcomes.lock().await;
                    if let Some(consumed) = args.get("consumed").and_then(Value::as_array) {
                        for c in consumed {
                            let kr = c["kp_ref"].as_str().unwrap_or("");
                            let at = c["at"].as_i64().unwrap_or(0);
                            ws.retain(|w| {
                                !(w.target_pk == request.pubkey && w.kp_ref == kr && w.at == at)
                            });
                        }
                    }
                    let mine: Vec<Value> = ws
                        .iter()
                        .filter(|w| w.target_pk == request.pubkey)
                        .map(|w| {
                            let mut obj = json!({
                                "kp_ref": w.kp_ref,
                                "welcome_64": w.welcome_64,
                                "at": w.at
                            });
                            if let Some(a) = w.after {
                                obj["after"] = json!(a);
                            }
                            obj
                        })
                        .collect();
                    let (mine, next) = Self::list_page(mine, args, size);
                    paged(json!({ "welcomes": mine }), next)
                }
                crate::contextvm::contracts::tools::JOIN_REQUEST_STORE => {
                    let gid = args["gid"].as_str().unwrap_or("").to_string();
                    let kp_ref = args["kp_ref"].as_str().unwrap_or("").to_string();
                    let kps = self.key_packages.lock().await;
                    let Some(kp) = kps.iter().find(|k| k.kp_ref == kp_ref) else {
                        let err_v = tool_err(&format!("Unknown key package ref: {kp_ref}"));
                        self.emit_response(relay, request, wrap_kind, token.as_deref(), err_v)
                            .await;
                        return;
                    };
                    if kp.pk != request.pubkey {
                        let err_v = tool_err(&format!("Unauthorized key package ref: {kp_ref}"));
                        self.emit_response(relay, request, wrap_kind, token.as_deref(), err_v)
                            .await;
                        return;
                    }
                    drop(kps);
                    let mut js = self.joins.lock().await;
                    let at = if let Some(ex) =
                        js.iter().find(|j| j.gid == gid && j.pk == request.pubkey)
                    {
                        ex.at
                    } else {
                        let t = now_unix_millis();
                        js.push(JoinRecordStored {
                            gid,
                            pk: request.pubkey.clone(),
                            kp_ref,
                            at: t,
                        });
                        t
                    };
                    ok(json!({ "at": at }))
                }
                crate::contextvm::contracts::tools::JOIN_REQUEST_TAKE_MANY => {
                    let mut js = self.joins.lock().await;
                    if let Some(consumed) = args.get("consumed").and_then(Value::as_array) {
                        for c in consumed {
                            let gid = c["gid"].as_str().unwrap_or("");
                            let pk = c["pk"].as_str().unwrap_or("");
                            let at = c["at"].as_i64().unwrap_or(0);
                            js.retain(|j| !(j.gid == gid && j.pk == pk && j.at == at));
                        }
                    }
                    // In the order the groups were asked for, each group
                    // with a position of its own.
                    let mut items = Vec::new();
                    let mut unfinished = Vec::new();
                    for g in args["groups"].as_array().into_iter().flatten() {
                        let gid = g["gid"].as_str().unwrap_or("");
                        let of_group: Vec<&JoinRecordStored> =
                            js.iter().filter(|j| j.gid == gid).collect();
                        let from = position_of(g.get("cursor")).min(of_group.len());
                        let room = size.map_or(usize::MAX, |size| size - items.len());
                        let to = from.saturating_add(room).min(of_group.len());
                        for j in &of_group[from..to] {
                            items.push(
                                json!({ "gid": j.gid, "pk": j.pk, "kp_ref": j.kp_ref, "at": j.at }),
                            );
                        }
                        if size.is_some() && (room == 0 || to < of_group.len()) {
                            unfinished.push(json!({ "gid": gid, "cursor": format!("at:{to}") }));
                        }
                    }
                    let next = (!unfinished.is_empty())
                        .then(|| json!({ "groups": unfinished, "limit": args["limit"] }));
                    paged(json!({ "requests": items }), next)
                }
                crate::contextvm::contracts::tools::MSG_POST => {
                    let gid = args["gid"].as_str().unwrap_or("").to_string();
                    let msg_64 = args["msg_64"].as_str().unwrap_or("").to_string();
                    let fault = *self.post_fault.lock().await;
                    if self.blind_after_post.load(Ordering::Relaxed) {
                        self.refuse_reads.store(true, Ordering::Relaxed);
                    }
                    match fault {
                        PostFault::Refused => tool_err("post refused"),
                        PostFault::Held => {
                            self.held_posts.lock().await.push((gid, msg_64));
                            tool_err("post refused")
                        }
                        PostFault::None | PostFault::AnswerLost => {
                            let earlier: Vec<(String, String)> =
                                self.held_posts.lock().await.drain(..).collect();
                            for (gid, msg_64) in earlier {
                                self.keep_post(gid, msg_64).await;
                            }
                            let rec = self.keep_post(gid, msg_64).await;
                            if fault == PostFault::AnswerLost {
                                tool_err("the answer was lost")
                            } else {
                                ok(json!({ "cursor": rec.cursor, "gid": rec.gid, "at": rec.at }))
                            }
                        }
                    }
                }
                crate::contextvm::contracts::tools::MSG_FETCH_MANY => {
                    let msgs = self.messages.lock().await;
                    let mut out = Vec::new();
                    let mut unfinished = Vec::new();
                    for g in args["groups"].as_array().into_iter().flatten() {
                        let gid = g["gid"].as_str().unwrap_or("");
                        let after = g.get("after").and_then(Value::as_i64);
                        let list = msgs.get(gid).map(Vec::as_slice).unwrap_or_default();
                        // The upper bound is taken when the read begins and
                        // every continuation keeps it, for the groups the
                        // first page did not reach as well.
                        let before = match size {
                            None => i64::MAX,
                            Some(_) => g
                                .get("before")
                                .and_then(Value::as_i64)
                                .unwrap_or_else(|| list.last().map_or(1, |m| m.cursor + 1)),
                        };
                        let room = size.map_or(usize::MAX, |size| size - out.len());
                        let mut wanted = list
                            .iter()
                            .filter(|m| m.cursor > after.unwrap_or(0) && m.cursor < before);
                        let mut reached = after;
                        for m in wanted.by_ref().take(room) {
                            out.push(json!({
                                "cursor": m.cursor, "gid": m.gid, "msg_64": m.msg_64, "at": m.at
                            }));
                            reached = Some(m.cursor);
                        }
                        if size.is_some() && (room == 0 || wanted.next().is_some()) {
                            let mut group = json!({ "gid": gid, "before": before });
                            if let Some(reached) = reached {
                                group["after"] = json!(reached);
                            }
                            unfinished.push(group);
                        }
                    }
                    let next = (!unfinished.is_empty())
                        .then(|| json!({ "groups": unfinished, "limit": args["limit"] }));
                    paged(json!({ "messages": out }), next)
                }
                crate::contextvm::contracts::tools::MSG_SUB_MANY => {
                    let tok = token.clone().unwrap_or_else(|| id.clone());
                    let gids: HashSet<String> = args["groups"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|g| g["gid"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let backlog = {
                        let msgs = self.messages.lock().await;
                        let mut out = Vec::new();
                        if let Some(groups) = args["groups"].as_array() {
                            for g in groups {
                                let gid = g["gid"].as_str().unwrap_or("");
                                let after = g.get("after").and_then(Value::as_i64).unwrap_or(0);
                                if let Some(list) = msgs.get(gid) {
                                    for m in list.iter().filter(|m| m.cursor > after) {
                                        out.push(m.clone());
                                    }
                                }
                            }
                        }
                        out
                    };
                    let (ch_tx, mut ch_rx) = mpsc::unbounded_channel();
                    self.stream_subscribers
                        .lock()
                        .await
                        .push((gids.clone(), ch_tx));
                    let srv = self.clone();
                    let rel = relay.clone();
                    let req = request.clone();
                    tokio::spawn(async move {
                        let start = json!({
                            "progressToken": tok, "progress": 1,
                            "cvm": { "type": "open-stream", "frameType": "start" }
                        });
                        srv.send_reply(&rel, &req, wrap_kind, jsonrpc_progress_notification(start))
                            .await;
                        let mut idx = 0i64;
                        for m in backlog {
                            let ch = json!({
                                "progressToken": tok, "progress": idx + 2,
                                "cvm": {
                                    "type": "open-stream", "frameType": "chunk", "chunkIndex": idx,
                                    "data": json!({ "cursor": m.cursor, "gid": m.gid, "msg_64": m.msg_64, "at": m.at }).to_string()
                                }
                            });
                            idx += 1;
                            srv.send_reply(
                                &rel,
                                &req,
                                wrap_kind,
                                jsonrpc_progress_notification(ch),
                            )
                            .await;
                        }
                        while let Some(m) = ch_rx.recv().await {
                            let ch = json!({
                                "progressToken": tok, "progress": idx + 2,
                                "cvm": {
                                    "type": "open-stream", "frameType": "chunk", "chunkIndex": idx,
                                    "data": json!({ "cursor": m.cursor, "gid": m.gid, "msg_64": m.msg_64, "at": m.at }).to_string()
                                }
                            });
                            idx += 1;
                            srv.send_reply(
                                &rel,
                                &req,
                                wrap_kind,
                                jsonrpc_progress_notification(ch),
                            )
                            .await;
                        }
                    });
                    return;
                }
                _ => json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32602, "message": format!("Tool {tool} not found") }
                }),
            };
            self.emit_response(relay, request, wrap_kind, token.as_deref(), resp)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[tokio::test]
    async fn stream_control_frames_have_increasing_positive_progress() {
        let relay = Arc::new(InMemoryRelay::new());
        let coord = FakeCordnServer::start(relay.clone());
        let mut inbound = relay.subscribe_all();
        let client_keys = Arc::new(NostrKeys::generate());
        let client = ContextVmClient::new(
            coord.keys.public_key_hex(),
            client_keys.clone(),
            relay.clone(),
            ContextVmConfig::default(),
        );
        let stream = client
            .stream(
                crate::contextvm::contracts::tools::MSG_SUB_MANY,
                json!({"groups": [{"gid": "g"}]}),
            )
            .await
            .unwrap();
        let request = relay
            .published
            .lock()
            .await
            .iter()
            .find_map(|event| giftwrap::unwrap_event(event, &coord.keys))
            .expect("stream request");
        let body: Value = serde_json::from_str(&request.inner.content).unwrap();
        let token = body["params"]["_meta"]["progressToken"]
            .as_str()
            .expect("progress token");

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let event = inbound.recv().await.expect("relay event");
                let Some(unwrapped) = giftwrap::unwrap_event(&event, &client_keys) else {
                    continue;
                };
                let body: Value = serde_json::from_str(&unwrapped.inner.content).unwrap();
                if body["params"]["cvm"]["frameType"] == "start" {
                    break;
                }
            }
        })
        .await
        .expect("coordinator stream start");
        // Probe the idle client with a server ping.
        coord
            .send_reply(
                &relay,
                &request.inner,
                Some(request.wrap_kind),
                jsonrpc_progress_notification(json!({
                    "progressToken": token,
                    "progress": 2,
                    "cvm": {"type": "open-stream", "frameType": "ping", "nonce": "probe"}
                })),
            )
            .await;

        let control_frames = || async {
            relay
                .published
                .lock()
                .await
                .iter()
                .filter_map(|event| giftwrap::unwrap_event(event, &coord.keys))
                .filter_map(|event| serde_json::from_str::<Value>(&event.inner.content).ok())
                .filter(|body| body["method"] == "notifications/progress")
                .collect::<Vec<_>>()
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if control_frames().await.len() == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client pong");
        stream.abort("test done");
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if control_frames().await.len() == 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client abort");
        let frames = control_frames().await;
        assert_eq!(frames[0]["params"]["cvm"]["frameType"], "pong");
        assert_eq!(frames[0]["params"]["progress"], 1);
        assert_eq!(frames[1]["params"]["cvm"]["frameType"], "abort");
        assert_eq!(frames[1]["params"]["progress"], 2);
    }

    #[tokio::test]
    async fn wrapped_plain_oversized_and_stream_round_trip() {
        let relay = Arc::new(InMemoryRelay::new());
        let coord = FakeCordnServer::start(relay.clone());

        // Wrapped client
        let keys = Arc::new(NostrKeys::generate());
        let client = ContextVmClient::new(
            coord.keys.public_key_hex(),
            keys,
            relay.clone(),
            ContextVmConfig::default(),
        );
        let echo_res = client
            .call("echo", json!({"a": 1, "b": "x"}), None)
            .await
            .unwrap();
        assert_eq!(echo_res, json!({"a": 1, "b": "x"}));
        assert!(
            client
                .server_capabilities()
                .await
                .contains(crate::contextvm::TAG_SUPPORT_OPEN_STREAM)
        );

        // CEP-35: the reply's tags told us the coordinator's name and icon.
        let info = client.server_info();
        assert_eq!(info.name.as_deref(), Some("Fake Coord"));
        assert_eq!(
            info.picture.as_deref(),
            Some("https://coord.example/icon.png")
        );

        // Plain client
        let plain_client = ContextVmClient::new(
            coord.keys.public_key_hex(),
            Arc::new(NostrKeys::generate()),
            relay.clone(),
            ContextVmConfig {
                wrap_mode: WrapMode::Plain,
                ..Default::default()
            },
        );
        assert_eq!(
            plain_client
                .call("echo", json!({"k": "v"}), None)
                .await
                .unwrap(),
            json!({"k": "v"})
        );

        // Oversized response (>48KB)
        let big = client.call("big", json!({}), None).await.unwrap();
        assert_eq!(big["blob"].as_str().unwrap().len(), 120_000);

        // Oversized request (>48KB)
        let req_big = client
            .call("echo", json!({ "payload": "y".repeat(90_000) }), None)
            .await
            .unwrap();
        assert_eq!(req_big["payload"].as_str().unwrap().len(), 90_000);

        // Tool error & flaky retry
        let err = client.call("err", json!({}), None).await.unwrap_err();
        assert!(err.to_string().contains("boom"));
        let flaky = client.call("flaky", json!({}), None).await.unwrap();
        assert_eq!(flaky["attempt"], 2);

        // CEP-41 stream ordering
        let mut stream = client.stream("stream", json!({})).await.unwrap();
        let mut indices = Vec::new();
        let mut saw_closed = false;
        let mut saw_result = false;
        while let Some(item) = stream.items.recv().await {
            match item {
                StreamItem::Chunk { index, .. } => indices.push(index),
                StreamItem::Closed => saw_closed = true,
                StreamItem::Result(v) => {
                    assert_eq!(v["subscribed"], true);
                    saw_result = true;
                }
                StreamItem::Error(e) => panic!("stream error: {e}"),
            }
        }
        assert_eq!(indices, vec![0, 1, 2]);
        assert!(saw_closed && saw_result);
    }

    /// The subscription can be up before anything asks whether it is: a
    /// relay that answers at once, and a caller that is slow to get going.
    /// Nothing listens for the news at that moment, and it has to be kept
    /// all the same, or every call from then on waits for it in vain.
    #[tokio::test]
    async fn a_subscription_that_came_up_unheard_is_still_known_to_be_up() {
        let relay = Arc::new(InMemoryRelay::new());
        let coord = FakeCordnServer::start(relay.clone());
        let client = ContextVmClient::new(
            coord.keys.public_key_hex(),
            Arc::new(NostrKeys::generate()),
            relay.clone(),
            ContextVmConfig::default(),
        );

        // The subscription comes up with nobody waiting on it: the relay
        // says so at once, and this test only steps aside for it.
        let inbound = tokio::spawn(client.clone().run_inbound_loop());
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        assert!(*client.subscribed_tx.borrow(), "the news was dropped");

        // A call made now finds it up, and is answered.
        *client.started_sub.lock().await = Some(inbound);
        let echoed = client.call("echo", json!({"a": 1}), None).await.unwrap();
        assert_eq!(echoed, json!({"a": 1}));
        assert!(*client.subscribed_tx.borrow());

        // One that is being started again is known not to be up, though
        // nobody is listening when that is said either.
        client.subscribed_tx.send_replace(false);
        assert!(!*client.subscribed_tx.borrow());
    }
}
