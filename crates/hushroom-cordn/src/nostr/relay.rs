//! Async NIP-01 + NIP-42 WebSocket relay client and pool (`tokio-tungstenite`).

use crate::nostr::event::{ClientMessage, Filter, NostrEvent, RelayMessage};
use crate::nostr::keys::NostrKeys;
use crate::nostr::signer::AccountSigner;
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Notify, RwLock, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;

static SUB_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_sub_id(prefix: &str) -> String {
    let n = SUB_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{n}")
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn normalize_relay_url(url: &str) -> Option<String> {
    let clean = url.trim().trim_end_matches('/').to_string();
    if clean.starts_with("wss://") || clean.starts_with("ws://") {
        Some(clean)
    } else {
        None
    }
}

/// The relays among `relays` with usable addresses, each once, in the order given.
pub fn normalize_relays(relays: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in relays {
        if let Some(norm) = normalize_relay_url(r)
            && seen.insert(norm.clone())
        {
            out.push(norm);
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct OkResult {
    pub event_id: String,
    pub accepted: bool,
    pub message: String,
}

#[derive(Clone, Debug)]
pub enum SubscriptionItem {
    Event(NostrEvent),
    Eose,
    Closed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerHealthState {
    Connecting,
    Connected,
    /// Not connected, and trying again by itself: a relay that was connected
    /// and dropped, or any relay while none can be reached.
    Backoff,
    /// Never reached while other relays were: it is left alone until
    /// [`RelayPool::reconnect`] asks for it.
    Unreachable,
    Closed,
}

/// How a relay of the pool is doing, and the last reason it couldn't be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayStatus {
    pub state: PeerHealthState,
    pub error: Option<String>,
}

/// How long a relay gets to connect for the first time before the pool
/// stops trying it by itself.
const FIRST_REACH: Duration = Duration::from_secs(5);
/// How long one attempt at connecting may take once a relay has been reached.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often relays are tried again while none of the pool can be reached,
/// which is what being offline looks like.
const OFFLINE_RETRY: Duration = Duration::from_secs(30);

/// What the relays of a pool share: whether any is connected, which tells a
/// relay that is down from a network that is, and how each is doing.
struct PoolShared {
    first_reach: Duration,
    connected: AtomicUsize,
    /// Some relay connected: the network is there.
    network_up: Notify,
    statuses: std::sync::Mutex<HashMap<String, RelayStatus>>,
    changed: watch::Sender<u64>,
}

impl PoolShared {
    fn new(first_reach: Duration) -> Arc<Self> {
        Arc::new(Self {
            first_reach,
            connected: AtomicUsize::new(0),
            network_up: Notify::new(),
            statuses: std::sync::Mutex::new(HashMap::new()),
            changed: watch::channel(0).0,
        })
    }

    fn note(&self, url: &str, state: PeerHealthState, error: Option<&str>) {
        {
            let mut statuses = self.statuses.lock().unwrap_or_else(|p| p.into_inner());
            if state == PeerHealthState::Closed {
                statuses.remove(url);
            } else {
                statuses.insert(
                    url.to_string(),
                    RelayStatus {
                        state,
                        error: error.map(str::to_string),
                    },
                );
            }
        }
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
}

enum PeerCmd {
    Publish {
        event: NostrEvent,
        reply: oneshot::Sender<Result<OkResult, String>>,
    },
    Subscribe {
        sub_id: String,
        filters: Vec<Filter>,
        tx: mpsc::UnboundedSender<SubscriptionItem>,
    },
    CloseSub {
        sub_id: String,
    },
    /// Try an unreachable relay again.
    Reconnect,
    Shutdown,
}

struct ActiveSub {
    filters: Vec<Filter>,
    tx: mpsc::UnboundedSender<SubscriptionItem>,
    auth_held: bool,
}

#[derive(Clone)]
pub struct RelayPeer {
    pub url: String,
    cmd_tx: mpsc::UnboundedSender<PeerCmd>,
    state: Arc<RwLock<PeerHealthState>>,
}

impl RelayPeer {
    pub fn connect(url: impl Into<String>, auth_keys: Option<Arc<NostrKeys>>) -> Self {
        Self::connect_with_signer(url, auth_keys.map(AccountSigner::from))
    }

    pub fn connect_with_signer(url: impl Into<String>, auth_signer: Option<AccountSigner>) -> Self {
        Self::connect_in(url, auth_signer, PoolShared::new(FIRST_REACH))
    }

    fn connect_in(
        url: impl Into<String>,
        auth_signer: Option<AccountSigner>,
        shared: Arc<PoolShared>,
    ) -> Self {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let url = normalize_relay_url(&url.into()).unwrap_or_default();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let state = Arc::new(RwLock::new(PeerHealthState::Connecting));
        let peer_url = url.clone();
        let peer_state = state.clone();
        tokio::spawn(async move {
            run_peer_loop(peer_url, auth_signer, peer_state, shared, cmd_rx).await;
        });
        Self { url, cmd_tx, state }
    }

    /// Tries a relay the pool gave up on again; nothing for one that is
    /// connected or already trying.
    pub fn reconnect(&self) {
        let _ = self.cmd_tx.send(PeerCmd::Reconnect);
    }

    pub async fn health(&self) -> PeerHealthState {
        *self.state.read().await
    }

    pub async fn publish(&self, event: NostrEvent, timeout: Duration) -> Result<OkResult, String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::Publish { event, reply: tx })
            .map_err(|_| format!("relay {} closed", self.url))?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(format!("relay {} dropped publish", self.url)),
            Err(_) => Err(format!("publish timed out on {}", self.url)),
        }
    }

    pub fn subscribe(&self, filters: Vec<Filter>) -> SubscriptionHandle {
        let sub_id = next_sub_id("sub");
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = self.cmd_tx.send(PeerCmd::Subscribe {
            sub_id: sub_id.clone(),
            filters,
            tx,
        });
        SubscriptionHandle {
            sub_id,
            rx,
            cmd_tx: self.cmd_tx.clone(),
        }
    }

    pub fn close(&self) {
        let _ = self.cmd_tx.send(PeerCmd::Shutdown);
    }
}

pub struct SubscriptionHandle {
    pub sub_id: String,
    rx: mpsc::UnboundedReceiver<SubscriptionItem>,
    cmd_tx: mpsc::UnboundedSender<PeerCmd>,
}

impl SubscriptionHandle {
    pub async fn recv(&mut self) -> Option<SubscriptionItem> {
        self.rx.recv().await
    }
}

impl Drop for SubscriptionHandle {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PeerCmd::CloseSub {
            sub_id: self.sub_id.clone(),
        });
    }
}

/// What ends a relay's wait between attempts at connecting.
enum Wait {
    /// The time is up.
    Timer(Duration),
    /// The time is up, or another relay connected: the network is back.
    Network(Duration),
    /// Somebody asks: the relay is left alone until then.
    Asked,
}

enum Waited {
    /// Try again; `asked` when it was asked for.
    Retry {
        asked: bool,
    },
    Shutdown,
}

/// Waits out the time between two attempts at connecting. A publish is
/// answered at once, as the relay is offline; subscriptions are kept for
/// when it connects.
async fn wait_offline(
    url: &str,
    err: &str,
    wait: Wait,
    shared: &PoolShared,
    cmd_rx: &mut mpsc::UnboundedReceiver<PeerCmd>,
    subs: &mut HashMap<String, ActiveSub>,
) -> Waited {
    let (time, network) = match wait {
        Wait::Timer(time) => (Some(time), false),
        Wait::Network(time) => (Some(time), true),
        Wait::Asked => (None, false),
    };
    let timer = async {
        match time {
            Some(time) => tokio::time::sleep(time).await,
            None => std::future::pending().await,
        }
    };
    let network_up = async {
        if network {
            shared.network_up.notified().await
        } else {
            std::future::pending().await
        }
    };
    tokio::pin!(timer);
    tokio::pin!(network_up);
    loop {
        tokio::select! {
            _ = &mut timer => return Waited::Retry { asked: false },
            _ = &mut network_up => return Waited::Retry { asked: false },
            cmd = cmd_rx.recv() => match cmd {
                Some(PeerCmd::Publish { reply, .. }) => {
                    let _ = reply.send(Err(format!("relay {url} offline: {err}")));
                }
                Some(PeerCmd::Subscribe { sub_id, filters, tx }) => {
                    subs.insert(sub_id, ActiveSub { filters, tx, auth_held: false });
                }
                Some(PeerCmd::CloseSub { sub_id }) => {
                    subs.remove(&sub_id);
                }
                Some(PeerCmd::Reconnect) => return Waited::Retry { asked: true },
                Some(PeerCmd::Shutdown) | None => return Waited::Shutdown,
            }
        }
    }
}

async fn run_peer_loop(
    url: String,
    auth_signer: Option<AccountSigner>,
    state: Arc<RwLock<PeerHealthState>>,
    shared: Arc<PoolShared>,
    mut cmd_rx: mpsc::UnboundedReceiver<PeerCmd>,
) {
    let mut subs: HashMap<String, ActiveSub> = HashMap::new();
    let mut backoff_ms = 500u64;
    // A relay that has been connected is tried again for as long as it
    // takes. One that never was gets `first_reach` to connect, and then is
    // left alone until it is asked for: see the failure arm below.
    let mut ever_connected = false;
    let mut first_try = tokio::time::Instant::now();
    let set = |now: PeerHealthState, error: Option<&str>| {
        let (state, shared, url) = (state.clone(), shared.clone(), url.clone());
        let error = error.map(str::to_string);
        async move {
            *state.write().await = now;
            shared.note(&url, now, error.as_deref());
        }
    };

    loop {
        set(PeerHealthState::Connecting, None).await;
        let others_up = shared.connected.load(Ordering::Relaxed) > 0;
        let limit = if ever_connected {
            CONNECT_TIMEOUT
        } else {
            shared.first_reach
        };
        let conn = if url.is_empty() {
            Err("empty relay url".to_string())
        } else {
            tokio::time::timeout(limit, tokio_tungstenite::connect_async(&url))
                .await
                .map_err(|_| "connect timeout".to_string())
                .and_then(|r| r.map(|(ws, _)| ws).map_err(|e| e.to_string()))
        };

        let ws = match conn {
            Ok(ws) => {
                backoff_ms = 500;
                ever_connected = true;
                shared.connected.fetch_add(1, Ordering::Relaxed);
                set(PeerHealthState::Connected, None).await;
                shared.network_up.notify_waiters();
                ws
            }
            Err(err) => {
                tracing::debug!(relay = %url, error = %err, "relay connect failed");
                let out_of_time = !ever_connected && first_try.elapsed() >= shared.first_reach;
                let others_still_up = shared.connected.load(Ordering::Relaxed) > 0;
                let wait = if !out_of_time {
                    set(PeerHealthState::Backoff, Some(&err)).await;
                    Wait::Timer(Duration::from_millis(backoff_ms))
                } else if others_up && others_still_up {
                    // Other relays were connected all through this attempt,
                    // so it is this relay that can't be reached.
                    set(PeerHealthState::Unreachable, Some(&err)).await;
                    Wait::Asked
                } else if others_still_up {
                    // The network came back during the attempt: one more.
                    set(PeerHealthState::Backoff, Some(&err)).await;
                    Wait::Timer(Duration::from_millis(500))
                } else {
                    // No relay is connected: the network is down, not this relay.
                    set(PeerHealthState::Backoff, Some(&err)).await;
                    Wait::Network(OFFLINE_RETRY)
                };
                match wait_offline(&url, &err, wait, &shared, &mut cmd_rx, &mut subs).await {
                    Waited::Shutdown => {
                        set(PeerHealthState::Closed, None).await;
                        return;
                    }
                    Waited::Retry { asked } => {
                        if asked || out_of_time {
                            first_try = tokio::time::Instant::now();
                            backoff_ms = 500;
                        } else {
                            backoff_ms = (backoff_ms * 2).min(30_000);
                        }
                        continue;
                    }
                }
            }
        };

        let (mut ws_tx, mut ws_rx) = ws.split();
        let mut pending_oks: HashMap<String, Vec<oneshot::Sender<Result<OkResult, String>>>> =
            HashMap::new();
        let mut auth_pending_id: Option<String> = None;

        // Re-issue active subscriptions on connect
        subs.retain(|_, s| !s.tx.is_closed());
        for (sub_id, sub) in &subs {
            let msg = ClientMessage::Req {
                sub_id: sub_id.clone(),
                filters: sub.filters.clone(),
            };
            if ws_tx
                .send(Message::Text(msg.encode().into()))
                .await
                .is_err()
            {
                break;
            }
        }

        let mut shutdown = false;
        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => match cmd {
                    Some(PeerCmd::Publish { event, reply }) => {
                        let id = event.id.clone();
                        let encoded = ClientMessage::Event(event).encode();
                        pending_oks.entry(id).or_default().push(reply);
                        if ws_tx.send(Message::Text(encoded.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(PeerCmd::Subscribe { sub_id, filters, tx }) => {
                        let encoded = ClientMessage::Req {
                            sub_id: sub_id.clone(),
                            filters: filters.clone(),
                        }
                        .encode();
                        subs.insert(sub_id, ActiveSub { filters, tx, auth_held: false });
                        if ws_tx.send(Message::Text(encoded.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(PeerCmd::CloseSub { sub_id }) => {
                        if subs.remove(&sub_id).is_some() {
                            let encoded = ClientMessage::Close { sub_id }.encode();
                            let _ = ws_tx.send(Message::Text(encoded.into())).await;
                        }
                    }
                    // Connected already.
                    Some(PeerCmd::Reconnect) => {}
                    Some(PeerCmd::Shutdown) | None => {
                        shutdown = true;
                        let _ = ws_tx.close().await;
                        break;
                    }
                },
                frame = ws_rx.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(parsed) = RelayMessage::decode(&text) else {
                            continue;
                        };
                        match parsed {
                            RelayMessage::Event { sub_id, event } => {
                                if let Some(sub) = subs.get(&sub_id) {
                                    let _ = sub.tx.send(SubscriptionItem::Event(event));
                                }
                            }
                            RelayMessage::Eose { sub_id } => {
                                if let Some(sub) = subs.get(&sub_id) {
                                    let _ = sub.tx.send(SubscriptionItem::Eose);
                                }
                            }
                            RelayMessage::Closed { sub_id, message } => {
                                let auth_required = message.to_ascii_lowercase().starts_with("auth-required")
                                    || message.to_ascii_lowercase().starts_with("restricted");
                                if auth_required && auth_signer.is_some()
                                    && let Some(sub) = subs.get_mut(&sub_id) {
                                        sub.auth_held = true;
                                        continue;
                                    }
                                if let Some(sub) = subs.remove(&sub_id) {
                                    let _ = sub.tx.send(SubscriptionItem::Closed(message));
                                }
                            }
                            RelayMessage::Ok { event_id, accepted, message } => {
                                if auth_pending_id.as_deref() == Some(event_id.as_str()) {
                                    auth_pending_id = None;
                                    if accepted {
                                        for (sub_id, sub) in subs.iter_mut() {
                                            sub.auth_held = false;
                                            let encoded = ClientMessage::Req {
                                                sub_id: sub_id.clone(),
                                                filters: sub.filters.clone(),
                                            }.encode();
                                            let _ = ws_tx.send(Message::Text(encoded.into())).await;
                                        }
                                    } else {
                                        let held_ids: Vec<String> = subs
                                            .iter()
                                            .filter(|(_, s)| s.auth_held)
                                            .map(|(k, _)| k.clone())
                                            .collect();
                                        for id in held_ids {
                                            if let Some(sub) = subs.remove(&id) {
                                                let _ = sub.tx.send(SubscriptionItem::Closed(format!(
                                                    "auth-required: {message}"
                                                )));
                                            }
                                        }
                                    }
                                    continue;
                                }
                                if let Some(q) = pending_oks.get_mut(&event_id) {
                                    if !q.is_empty() {
                                        let tx = q.remove(0);
                                        let _ = tx.send(Ok(OkResult { event_id: event_id.clone(), accepted, message }));
                                    }
                                    if q.is_empty() {
                                        pending_oks.remove(&event_id);
                                    }
                                }
                            }
                            RelayMessage::Auth { challenge } => {
                                if let Some(signer) = &auth_signer
                                    && let Ok(auth_ev) = signer
                                        .sign_event(
                                            now_unix_secs(),
                                            22242,
                                            vec![
                                                vec!["relay".into(), url.clone()],
                                                vec!["challenge".into(), challenge],
                                            ],
                                            "",
                                        )
                                        .await
                                    {
                                        auth_pending_id = Some(auth_ev.id.clone());
                                        let _ = ws_tx.send(Message::Text(ClientMessage::Auth(auth_ev).encode().into())).await;
                                    }
                            }
                            RelayMessage::Notice { message } => {
                                tracing::debug!(relay = %url, notice = %message, "relay NOTICE");
                            }
                            RelayMessage::Other => {}
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = ws_tx.send(Message::Pong(p)).await;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => {
                        tracing::debug!(relay = %url, error = %e, "relay websocket error");
                        break;
                    }
                    None => break,
                }
            }
        }

        // Fail remaining in-flight OKs before reconnecting
        for (_, q) in pending_oks.drain() {
            for tx in q {
                let _ = tx.send(Err(format!("relay {url} disconnected")));
            }
        }

        shared.connected.fetch_sub(1, Ordering::Relaxed);
        if shutdown {
            set(PeerHealthState::Closed, None).await;
            return;
        }
        set(PeerHealthState::Backoff, Some("disconnected")).await;
        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
        backoff_ms = (backoff_ms * 2).min(30_000);
    }
}

/// Manages a pool of shared `RelayPeer` connections keyed by URL + auth identity.
#[derive(Clone)]
pub struct RelayPool {
    auth_signer: Option<AccountSigner>,
    peers: Arc<Mutex<HashMap<String, RelayPeer>>>,
    shared: Arc<PoolShared>,
}

/// Waits for the first publish attempt a relay accepts. Attempts still running
/// are left to finish; when none is accepted, the last refusal or error says why.
async fn first_accepted(
    attempts: Vec<tokio::task::JoinHandle<Result<OkResult, String>>>,
) -> Result<OkResult, String> {
    let mut pending: futures_util::stream::FuturesUnordered<_> = attempts.into_iter().collect();
    let mut last_err = "all relays failed".to_string();
    while let Some(joined) = pending.next().await {
        match joined {
            Ok(Ok(ok)) if ok.accepted => return Ok(ok),
            Ok(Ok(ok)) => last_err = format!("rejected: {}", ok.message),
            Ok(Err(e)) => last_err = e,
            Err(_) => {}
        }
    }
    Err(last_err)
}

impl RelayPool {
    pub fn new(auth_keys: Option<Arc<NostrKeys>>) -> Self {
        Self::with_signer(auth_keys.map(AccountSigner::from))
    }

    pub fn with_signer(auth_signer: Option<AccountSigner>) -> Self {
        Self::with_first_reach(auth_signer, FIRST_REACH)
    }

    fn with_first_reach(auth_signer: Option<AccountSigner>, first_reach: Duration) -> Self {
        Self {
            auth_signer,
            peers: Arc::new(Mutex::new(HashMap::new())),
            shared: PoolShared::new(first_reach),
        }
    }

    /// How each relay the pool has used is doing, by its address.
    pub fn statuses(&self) -> HashMap<String, RelayStatus> {
        self.shared
            .statuses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Changes whenever [`Self::statuses`] would say something else.
    pub fn status_changes(&self) -> watch::Receiver<u64> {
        self.shared.changed.subscribe()
    }

    /// Tries a relay the pool gave up on again: see [`PeerHealthState::Unreachable`].
    pub async fn reconnect(&self, url: &str) {
        if let Some(peer) = self.peer(url).await {
            peer.reconnect();
        }
    }

    fn unreachable(&self, url: &str) -> bool {
        self.shared
            .statuses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
            .is_some_and(|status| status.state == PeerHealthState::Unreachable)
    }

    pub async fn peer(&self, url: &str) -> Option<RelayPeer> {
        let norm = normalize_relay_url(url)?;
        let mut guard = self.peers.lock().await;
        if let Some(existing) = guard.get(&norm) {
            return Some(existing.clone());
        }
        let peer =
            RelayPeer::connect_in(norm.clone(), self.auth_signer.clone(), self.shared.clone());
        guard.insert(norm, peer.clone());
        Some(peer)
    }

    pub async fn peers_for(&self, urls: &[String]) -> Vec<RelayPeer> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for u in urls {
            if let Some(norm) = normalize_relay_url(u)
                && seen.insert(norm.clone())
                && let Some(p) = self.peer(&norm).await
            {
                out.push(p);
            }
        }
        out
    }

    /// Publishes an event to all `relays`, and returns as soon as one relay
    /// accepts it. The others go on in their own tasks: a relay that is slow
    /// or can't be reached holds nobody up.
    pub async fn publish(
        &self,
        relays: &[String],
        event: NostrEvent,
        timeout: Duration,
    ) -> Result<OkResult, String> {
        let peers = self.peers_for(relays).await;
        if peers.is_empty() {
            return Err("no valid relays configured".into());
        }
        let mut attempts = Vec::with_capacity(peers.len());
        for p in peers {
            let ev = event.clone();
            attempts.push(tokio::spawn(async move { p.publish(ev, timeout).await }));
        }
        first_accepted(attempts).await
    }

    pub async fn close_all(&self) {
        let mut guard = self.peers.lock().await;
        for (_, p) in guard.drain() {
            p.close();
        }
    }
}

#[derive(Clone, Debug)]
pub struct QueryResult {
    pub events: Vec<NostrEvent>,
    pub answered: usize,
}

impl QueryResult {
    pub fn newest_by_author(&self) -> HashMap<String, NostrEvent> {
        let mut out: HashMap<String, NostrEvent> = HashMap::new();
        for ev in &self.events {
            let replace = out
                .get(&ev.pubkey)
                .is_none_or(|cur| ev.created_at > cur.created_at);
            if replace {
                out.insert(ev.pubkey.clone(), ev.clone());
            }
        }
        out
    }
}

/// Queries stored events matching `filter` across `relays` up to `timeout` (or `grace` after EOSE).
pub async fn query_relays(
    pool: &RelayPool,
    relays: &[String],
    filter: Filter,
    timeout: Duration,
    grace: Option<Duration>,
) -> QueryResult {
    // A relay the pool gave up on answers nothing: asking it would only
    // make the query wait out its whole timeout.
    let peers: Vec<RelayPeer> = pool
        .peers_for(relays)
        .await
        .into_iter()
        .filter(|peer| !pool.unreachable(&peer.url))
        .collect();
    if peers.is_empty() {
        return QueryResult {
            events: Vec::new(),
            answered: 0,
        };
    }

    enum Ev {
        Event(NostrEvent),
        Eose,
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut handles = Vec::with_capacity(peers.len());
    for peer in &peers {
        let mut sub = peer.subscribe(vec![filter.clone()]);
        let tx_clone = tx.clone();
        handles.push(tokio::spawn(async move {
            while let Some(item) = sub.recv().await {
                match item {
                    SubscriptionItem::Event(ev) => {
                        if ev.verify().is_ok() {
                            let _ = tx_clone.send(Ev::Event(ev));
                        }
                    }
                    SubscriptionItem::Eose => {
                        let _ = tx_clone.send(Ev::Eose);
                        break;
                    }
                    SubscriptionItem::Closed(_) => break,
                }
            }
        }));
    }
    drop(tx);

    let mut by_id: HashMap<String, NostrEvent> = HashMap::new();
    let mut answered = 0usize;
    let total = peers.len();
    let deadline = tokio::time::Instant::now() + timeout;
    let mut grace_deadline: Option<tokio::time::Instant> = None;

    loop {
        let wait_until = grace_deadline.map_or(deadline, |g| g.min(deadline));
        let item = match tokio::time::timeout_at(wait_until, rx.recv()).await {
            Ok(Some(ev)) => ev,
            Ok(None) | Err(_) => break,
        };
        match item {
            Ev::Event(ev) => {
                by_id.entry(ev.id.clone()).or_insert(ev);
            }
            Ev::Eose => {
                answered += 1;
                if answered >= total {
                    break;
                }
                if grace_deadline.is_none()
                    && let Some(g) = grace
                {
                    grace_deadline = Some(tokio::time::Instant::now() + g);
                }
            }
        }
    }

    for h in handles {
        h.abort();
    }

    QueryResult {
        events: by_id.into_values().collect(),
        answered,
    }
}

impl RelayPool {
    /// Queries a parameterized replaceable event (`kind` + `author` + `#d`) and returns both the
    /// newest matching verified event and the count of relays that responded.
    pub async fn query_replaceable_with_answered(
        &self,
        relays: &[String],
        author_pubkey: &str,
        kind: u16,
        d_tag: &str,
        timeout: Duration,
    ) -> Result<(Option<NostrEvent>, usize), String> {
        let norm_relays = normalize_relays(relays);
        if norm_relays.is_empty() {
            return Err("no valid relays configured".into());
        }
        let author = author_pubkey.trim().to_ascii_lowercase();
        let mut tags = BTreeMap::new();
        tags.insert('d', vec![d_tag.to_string()]);
        let filter = Filter {
            kinds: Some(vec![kind]),
            authors: Some(vec![author.clone()]),
            tags,
            limit: Some(5),
            ..Default::default()
        };
        let res = query_relays(
            self,
            &norm_relays,
            filter,
            timeout,
            Some(Duration::from_millis(600)),
        )
        .await;
        let best = res
            .events
            .into_iter()
            .filter(|ev| {
                ev.kind == kind && ev.pubkey.eq_ignore_ascii_case(&author) && ev.d_tag() == d_tag
            })
            .max_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        Ok((best, res.answered))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(accepted: bool) -> Result<OkResult, String> {
        Ok(OkResult {
            event_id: "e".into(),
            accepted,
            message: if accepted {
                String::new()
            } else {
                "blocked".into()
            },
        })
    }

    /// A relay that takes connections and holds them open.
    async fn live_relay() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                        while let Some(Ok(_)) = ws.next().await {}
                    }
                });
            }
        });
        format!("ws://{addr}")
    }

    /// A relay that hangs up on everyone, and counts who tried.
    async fn dead_relay() -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = tries.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::Relaxed);
                drop(stream);
            }
        });
        (format!("ws://{addr}"), tries)
    }

    async fn becomes(pool: &RelayPool, url: &str, state: PeerHealthState) {
        for _ in 0..250 {
            if pool.statuses().get(url).map(|status| status.state) == Some(state) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!(
            "{url} never became {state:?}: {:?}",
            pool.statuses().get(url)
        );
    }

    const QUICK: Duration = Duration::from_millis(300);

    #[tokio::test]
    async fn a_relay_never_reached_is_left_alone_until_asked() {
        let pool = RelayPool::with_first_reach(None, QUICK);
        let live = live_relay().await;
        let (dead, tries) = dead_relay().await;
        pool.peer(&live).await.unwrap();
        becomes(&pool, &live, PeerHealthState::Connected).await;
        let peer = pool.peer(&dead).await.unwrap();
        becomes(&pool, &dead, PeerHealthState::Unreachable).await;
        assert!(pool.statuses()[&dead].error.is_some(), "it says why");

        let tried = tries.load(Ordering::Relaxed);
        assert!(tried >= 1);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            tries.load(Ordering::Relaxed),
            tried,
            "not tried again by itself"
        );

        // Nothing waits on it: a publish is refused at once and a query skips it.
        let event = AccountSigner::from(Arc::new(NostrKeys::generate()))
            .sign_event(now_unix_secs(), 1, vec![], "hi")
            .await
            .unwrap();
        let refused = tokio::time::timeout(
            Duration::from_millis(500),
            peer.publish(event, Duration::from_secs(30)),
        )
        .await
        .expect("answered at once");
        assert!(refused.unwrap_err().contains("offline"));
        let asked = tokio::time::timeout(
            Duration::from_millis(500),
            query_relays(
                &pool,
                std::slice::from_ref(&dead),
                Filter::default(),
                Duration::from_secs(30),
                None,
            ),
        )
        .await
        .expect("an unreachable relay is not asked");
        assert_eq!(asked.answered, 0);

        pool.reconnect(&dead).await;
        for _ in 0..100 {
            if tries.load(Ordering::Relaxed) > tried {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            tries.load(Ordering::Relaxed) > tried,
            "tried again once asked"
        );
        becomes(&pool, &dead, PeerHealthState::Unreachable).await;
    }

    #[tokio::test]
    async fn relays_keep_trying_while_none_is_reached_and_settle_once_one_is() {
        let pool = RelayPool::with_first_reach(None, QUICK);
        let (dead, tries) = dead_relay().await;
        pool.peer(&dead).await.unwrap();
        // With no relay connected this is what being offline looks like, so
        // the relay waits for the network instead of being given up on.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(pool.statuses()[&dead].state, PeerHealthState::Backoff);
        let tried = tries.load(Ordering::Relaxed);

        // A relay connects: the network is there, so the other is tried
        // again at once, and given up on when it still can't be reached.
        let live = live_relay().await;
        pool.peer(&live).await.unwrap();
        becomes(&pool, &live, PeerHealthState::Connected).await;
        becomes(&pool, &dead, PeerHealthState::Unreachable).await;
        assert!(tries.load(Ordering::Relaxed) > tried);
    }

    #[tokio::test]
    async fn a_publish_returns_at_the_first_relay_that_accepts() {
        // One relay never answers within its timeout; another accepts at once.
        let stuck = tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Err::<OkResult, String>("publish timed out".into())
        });
        let refused = tokio::spawn(async { ok(false) });
        let accepted = tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            ok(true)
        });
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            first_accepted(vec![stuck, refused, accepted]),
        )
        .await
        .expect("an accepting relay answers without waiting for the stuck one");
        assert!(result.unwrap().accepted);
    }

    #[tokio::test]
    async fn a_publish_no_relay_accepts_says_why() {
        let offline = tokio::spawn(async { Err::<OkResult, String>("relay offline".into()) });
        let refused = tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            ok(false)
        });
        let error = first_accepted(vec![offline, refused]).await.unwrap_err();
        assert_eq!(error, "rejected: blocked");
    }
}
