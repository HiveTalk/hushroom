//! Async NIP-01 + NIP-42 WebSocket relay client and pool (`tokio-tungstenite`).

use crate::nostr::event::{ClientMessage, Filter, NostrEvent, RelayMessage};
use crate::nostr::keys::NostrKeys;
use crate::nostr::signer::AccountSigner;
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, Mutex, RwLock};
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
    Backoff,
    Closed,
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
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let url = normalize_relay_url(&url.into()).unwrap_or_default();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let state = Arc::new(RwLock::new(PeerHealthState::Connecting));
        let peer_url = url.clone();
        let peer_state = state.clone();
        tokio::spawn(async move {
            run_peer_loop(peer_url, auth_signer, peer_state, cmd_rx).await;
        });
        Self { url, cmd_tx, state }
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

    pub fn subscribe(
        &self,
        filters: Vec<Filter>,
    ) -> SubscriptionHandle {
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

async fn run_peer_loop(
    url: String,
    auth_signer: Option<AccountSigner>,
    state: Arc<RwLock<PeerHealthState>>,
    mut cmd_rx: mpsc::UnboundedReceiver<PeerCmd>,
) {
    let mut subs: HashMap<String, ActiveSub> = HashMap::new();
    let mut backoff_ms = 500u64;

    loop {
        *state.write().await = PeerHealthState::Connecting;
        let conn = if url.is_empty() {
            Err("empty relay url".to_string())
        } else {
            tokio::time::timeout(
                Duration::from_secs(10),
                tokio_tungstenite::connect_async(&url),
            )
            .await
            .map_err(|_| "connect timeout".to_string())
            .and_then(|r| r.map(|(ws, _)| ws).map_err(|e| e.to_string()))
        };

        let ws = match conn {
            Ok(ws) => {
                backoff_ms = 500;
                *state.write().await = PeerHealthState::Connected;
                ws
            }
            Err(err) => {
                tracing::debug!(relay = %url, error = %err, "relay connect failed");
                *state.write().await = PeerHealthState::Backoff;
                let sleep_until = tokio::time::sleep(Duration::from_millis(backoff_ms));
                tokio::pin!(sleep_until);
                let mut shutdown = false;
                loop {
                    tokio::select! {
                        _ = &mut sleep_until => break,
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
                            Some(PeerCmd::Shutdown) | None => {
                                shutdown = true;
                                break;
                            }
                        }
                    }
                }
                if shutdown {
                    *state.write().await = PeerHealthState::Closed;
                    return;
                }
                backoff_ms = (backoff_ms * 2).min(30_000);
                continue;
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
            if ws_tx.send(Message::Text(msg.encode().into())).await.is_err() {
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
                                if auth_required && auth_signer.is_some() {
                                    if let Some(sub) = subs.get_mut(&sub_id) {
                                        sub.auth_held = true;
                                        continue;
                                    }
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
                                if let Some(signer) = &auth_signer {
                                    if let Ok(auth_ev) = signer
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

        if shutdown {
            *state.write().await = PeerHealthState::Closed;
            return;
        }
        *state.write().await = PeerHealthState::Backoff;
        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
        backoff_ms = (backoff_ms * 2).min(30_000);
    }
}

/// Manages a pool of shared `RelayPeer` connections keyed by URL + auth identity.
#[derive(Clone)]
pub struct RelayPool {
    auth_signer: Option<AccountSigner>,
    peers: Arc<Mutex<HashMap<String, RelayPeer>>>,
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
        Self {
            auth_signer,
            peers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn peer(&self, url: &str) -> Option<RelayPeer> {
        let norm = normalize_relay_url(url)?;
        let mut guard = self.peers.lock().await;
        if let Some(existing) = guard.get(&norm) {
            return Some(existing.clone());
        }
        let peer = RelayPeer::connect_with_signer(norm.clone(), self.auth_signer.clone());
        guard.insert(norm, peer.clone());
        Some(peer)
    }

    pub async fn peers_for(&self, urls: &[String]) -> Vec<RelayPeer> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for u in urls {
            if let Some(norm) = normalize_relay_url(u) {
                if seen.insert(norm.clone()) {
                    if let Some(p) = self.peer(&norm).await {
                        out.push(p);
                    }
                }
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
    let peers = pool.peers_for(relays).await;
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
                if grace_deadline.is_none() {
                    if let Some(g) = grace {
                        grace_deadline = Some(tokio::time::Instant::now() + g);
                    }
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
        let res = query_relays(self, &norm_relays, filter, timeout, Some(Duration::from_millis(600))).await;
        let best = res
            .events
            .into_iter()
            .filter(|ev| {
                ev.kind == kind
                    && ev.pubkey.eq_ignore_ascii_case(&author)
                    && ev.d_tag() == d_tag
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
            message: if accepted { String::new() } else { "blocked".into() },
        })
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
