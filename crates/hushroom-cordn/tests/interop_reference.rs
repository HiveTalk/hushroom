//! Hushroom against the reference Cordn client and coordinator, both ways.
//!
//! The vectors and the fuzz tests check this crate against files. This checks
//! it against the other implementation while both run: the reference
//! coordinator and reference clients (TypeScript, on ts-mls) in one Node
//! process, Hushroom's runtime in this one, meeting on a relay on this
//! machine. Nothing here reaches the network.
//!
//! It needs a checkout of <https://github.com/Cordn-msg/cordn> with its
//! dependencies installed (`pnpm install --frozen-lockfile`) and `node` on
//! the path. Name the checkout in `HUSHROOM_CORDN_REFERENCE` to run it;
//! without that the tests pass without doing anything, so plain `cargo test`
//! needs no Node. CI runs it against a pinned commit (the `interop` job).

#[path = "support/blossom.rs"]
mod blossom;
#[path = "support/nostr_relay.rs"]
mod nostr_relay;

use std::collections::VecDeque;
use std::future::Future;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::pin::Pin;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hushroom_cordn::chat::kinds::{KIND_REACTION, KIND_TEXT};
use hushroom_cordn::chat::references::MessageTarget;
use hushroom_cordn::codec::imeta::Imeta;
use hushroom_cordn::contextvm::client::{ContextVmTransport, RelayTransport, TransportEvent};
use hushroom_cordn::nostr::event::NostrEvent;
use hushroom_cordn::nostr::relay::RelayPool;
use hushroom_cordn::runtime::{
    AccountRuntime, CHANGE_NOTICE_EVENT_PREFIX, FORK_KEPT_NOTICE, Repair, TransportOverride,
    UNREADABLE_EVENT_PREFIX, UNREADABLE_NOTICE,
};
use hushroom_cordn::store::CordnStore;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

const REFERENCE: &str = "HUSHROOM_CORDN_REFERENCE";
const DRIVER: &str = include_str!("interop/reference_driver.mjs");
const MARK: &str = "@@hushroom-interop ";
/// Far longer than any step takes; a step that hangs fails here.
const STEP: Duration = Duration::from_secs(90);

/// The reference coordinator and clients, in a Node process this test owns.
struct Reference {
    io: Arc<Mutex<(ChildStdin, BufReader<ChildStdout>)>>,
    said: Arc<Mutex<VecDeque<String>>>,
    child: Child,
    script: PathBuf,
    next_id: AtomicU64,
}

impl Reference {
    fn start(checkout: PathBuf) -> Self {
        static COPIES: AtomicU64 = AtomicU64::new(0);
        let package = checkout.join("packages/cli");
        assert!(
            package.join("node_modules").is_dir(),
            "{REFERENCE} names {checkout:?}, which is not a Cordn checkout with its dependencies installed",
        );
        // The driver's imports resolve only from inside the package.
        let script = package.join("src").join(format!(
            "hushroom-interop-{}-{}.mjs",
            std::process::id(),
            COPIES.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&script, DRIVER).unwrap();
        let mut child = Command::new("node")
            .arg(&script)
            .current_dir(&package)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node has to be on the path to run the reference client");
        let said = Arc::new(Mutex::new(VecDeque::new()));
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let kept = said.clone();
        std::thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let mut kept = kept.lock().unwrap();
                if kept.len() == 200 {
                    kept.pop_front();
                }
                kept.push_back(line);
            }
        });
        let io = (
            child.stdin.take().unwrap(),
            BufReader::new(child.stdout.take().unwrap()),
        );
        Self {
            io: Arc::new(Mutex::new(io)),
            said,
            child,
            script,
            next_id: AtomicU64::new(1),
        }
    }

    fn stderr(&self) -> String {
        let said = self.said.lock().unwrap();
        said.iter().cloned().collect::<Vec<_>>().join("\n")
    }

    /// One request to the driver and its answer. A refusal or a step that
    /// never answers fails the test, with what the reference side printed.
    async fn ask(&self, cmd: &str, mut request: Value) -> Value {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        request["cmd"] = json!(cmd);
        request["id"] = json!(id);
        let line = request.to_string();
        let io = self.io.clone();
        let exchange = tokio::task::spawn_blocking(move || {
            let mut io = io.lock().unwrap();
            writeln!(io.0, "{line}").unwrap();
            io.0.flush().unwrap();
            loop {
                let mut got = String::new();
                if io.1.read_line(&mut got).unwrap() == 0 {
                    return None;
                }
                if let Some(answer) = got.strip_prefix(MARK) {
                    return Some(serde_json::from_str::<Value>(answer).unwrap());
                }
            }
        });
        let answer = match tokio::time::timeout(STEP, exchange).await {
            Ok(Ok(Some(answer))) => answer,
            Ok(_) => panic!(
                "the reference side stopped during {cmd}:\n{}",
                self.stderr()
            ),
            Err(_) => panic!(
                "the reference side did not answer {cmd}:\n{}",
                self.stderr()
            ),
        };
        assert_eq!(answer["id"], json!(id), "answers out of step");
        assert!(
            answer["ok"] == json!(true),
            "the reference side refused {cmd} {request}:\n{}\n{}",
            answer["error"].as_str().unwrap_or_default(),
            self.stderr()
        );
        answer["result"].clone()
    }
}

impl Drop for Reference {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.script);
    }
}

/// The way out to the relay, with a door that can hold one request back, so
/// that a test decides which of two commits the coordinator is given first.
struct Gate {
    out: RelayTransport,
    /// How many more requests pass before one waits. `None` holds none.
    passes: Mutex<Option<usize>>,
    waiting: Notify,
    open: Notify,
}

impl Gate {
    fn new(out: RelayTransport) -> Arc<Self> {
        Arc::new(Self {
            out,
            passes: Mutex::new(None),
            waiting: Notify::new(),
            open: Notify::new(),
        })
    }

    /// Lets this many requests out and holds the one after them.
    fn hold_after(&self, passes: usize) {
        *self.passes.lock().unwrap() = Some(passes);
    }

    /// Returns once a request is being held.
    async fn held(&self) {
        tokio::time::timeout(STEP, self.waiting.notified())
            .await
            .expect("no request reached the gate");
    }

    fn let_go(&self) {
        self.open.notify_one();
    }
}

impl ContextVmTransport for Gate {
    fn publish(
        &self,
        event: NostrEvent,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async move {
            let hold = {
                let mut passes = self.passes.lock().unwrap();
                match *passes {
                    Some(0) => {
                        *passes = None;
                        true
                    }
                    Some(left) => {
                        *passes = Some(left - 1);
                        false
                    }
                    None => false,
                }
            };
            if hold {
                self.waiting.notify_one();
                self.open.notified().await;
            }
            self.out.publish(event, timeout).await
        })
    }

    fn subscribe_to(
        &self,
        recipient_pubkey: &str,
        since: i64,
    ) -> Pin<Box<dyn Future<Output = mpsc::UnboundedReceiver<TransportEvent>> + Send + '_>> {
        self.out.subscribe_to(recipient_pubkey, since)
    }
}

/// One relay, the reference coordinator on it, a place for blobs, and
/// whoever joins.
struct World {
    relay: String,
    coordinator: String,
    media: String,
    reference: Reference,
}

impl World {
    /// `None` when no reference checkout was named: there is nothing to run
    /// against.
    async fn start() -> Option<Self> {
        let Some(checkout) = std::env::var_os(REFERENCE).filter(|v| !v.is_empty()) else {
            eprintln!("skipped: set {REFERENCE} to a Cordn checkout to run this");
            return None;
        };
        let relay = nostr_relay::start().await;
        let media = blossom::start().await;
        let reference = Reference::start(PathBuf::from(checkout));
        let started = reference
            .ask("start", json!({ "relay": relay, "media": media }))
            .await;
        let coordinator = started["serverPubkey"].as_str().unwrap().to_string();
        Some(Self {
            relay,
            coordinator,
            media,
            reference,
        })
    }

    fn way_out(&self) -> RelayTransport {
        RelayTransport::new(RelayPool::new(None), vec![self.relay.clone()])
    }

    /// A reference client with a key package published; its public key.
    async fn reference_client(&self, name: &str) -> String {
        let made = self.reference.ask("session", json!({ "name": name })).await;
        self.reference
            .ask("genKeyPackage", json!({ "name": name }))
            .await;
        made["pubkey"].as_str().unwrap().to_string()
    }

    /// A Hushroom account that reaches the coordinator through the relay,
    /// with its key packages published.
    async fn hushroom(&self, name: &str) -> Hushroom {
        self.hushroom_through(name, Arc::new(self.way_out())).await
    }

    /// The same, reaching the relay through `transport`.
    async fn hushroom_through(
        &self,
        name: &str,
        transport: Arc<dyn ContextVmTransport>,
    ) -> Hushroom {
        let dir = tempfile::tempdir().unwrap();
        CordnStore::open(dir.path())
            .unwrap()
            .set_blossom_servers(std::slice::from_ref(&self.media))
            .unwrap();
        let runtime = AccountRuntime::create_identity(
            dir.path(),
            Some(name),
            TransportOverride::Fixed(transport),
        )
        .unwrap();
        runtime
            .add_coordinator(
                &self.coordinator,
                Some("Reference"),
                vec![self.relay.clone()],
                true,
            )
            .unwrap();
        runtime
            .reconcile_key_packages(&self.coordinator)
            .await
            .unwrap();
        Hushroom { runtime, _dir: dir }
    }

    /// The reference client joins the group it was just invited to.
    async fn join(&self, name: &str) -> Value {
        self.reference
            .ask("join", json!({ "name": name, "alias": "g" }))
            .await
    }

    async fn say(&self, name: &str, text: &str) {
        self.reference
            .ask("send", json!({ "name": name, "alias": "g", "text": text }))
            .await;
    }

    /// The reference client catches up; what it then holds. Anything it could
    /// not read fails the test.
    async fn sync(&self, name: &str) -> Value {
        let synced = self
            .reference
            .ask("sync", json!({ "name": name, "alias": "g" }))
            .await;
        assert_eq!(
            synced["issues"],
            json!([]),
            "{name} (reference) could not read something"
        );
        synced
    }

    /// Each of these reference clients, caught up, is in this epoch.
    async fn agree(&self, names: &[&str], epoch: &str) {
        for name in names {
            let synced = self.sync(name).await;
            assert_eq!(
                synced["group"]["epoch"],
                json!(epoch),
                "{name} is in another epoch"
            );
        }
    }

    /// The texts the reference client holds after catching up, in order.
    async fn heard(&self, name: &str) -> Vec<String> {
        texts_of(&self.sync(name).await)
    }
}

fn texts_of(synced: &Value) -> Vec<String> {
    synced["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == json!(KIND_TEXT))
        .map(|m| m["content"].as_str().unwrap().to_string())
        .collect()
}

struct Hushroom {
    runtime: Arc<AccountRuntime>,
    _dir: tempfile::TempDir,
}

impl Hushroom {
    fn pubkey(&self) -> String {
        self.runtime.pubkey_hex()
    }

    async fn say(&self, gid: &str, text: &str) {
        self.runtime.send_text(gid, text, None).await.unwrap();
    }

    /// The texts this account holds after catching up, in order.
    async fn heard(&self, gid: &str) -> Vec<String> {
        self.runtime.catch_up_group(gid).await.unwrap();
        self.texts(gid)
    }

    fn texts(&self, gid: &str) -> Vec<String> {
        self.runtime
            .store_messages(gid)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_TEXT)
            .map(|m| m.content)
            .collect()
    }

    fn epoch(&self, gid: &str) -> String {
        self.runtime
            .store_group(gid)
            .unwrap()
            .unwrap()
            .epoch
            .to_string()
    }

    fn group_name(&self, gid: &str) -> String {
        let group = self.runtime.store_group(gid).unwrap().unwrap();
        group.metadata.unwrap().name
    }

    /// How far along the group's stream this account has read.
    fn read_to(&self, gid: &str) -> i64 {
        self.runtime.store_group(gid).unwrap().unwrap().last_cursor
    }

    /// The lines the timeline holds that say `notice`.
    fn said(&self, gid: &str, notice: &str) -> usize {
        let held = self.runtime.store_messages(gid).unwrap();
        held.iter().filter(|m| m.content == notice).count()
    }

    fn is_stale(&self, gid: &str) -> bool {
        self.runtime
            .store_group(gid)
            .unwrap()
            .unwrap()
            .branch
            .is_some()
    }

    /// Accepts the one invitation waiting for this account; the group's id.
    async fn join(&self) -> String {
        self.runtime.poll_inbox().await.unwrap();
        let welcomes = self.runtime.store_pending_welcomes().unwrap();
        assert_eq!(welcomes.len(), 1, "one invitation should be waiting");
        self.runtime.accept_welcome(&welcomes[0]).await.unwrap().gid
    }
}

/// Text long enough that it cannot travel in one relay event, so it goes by
/// the chunked transfer both sides have to agree on.
fn long_text(from: &str) -> String {
    let mut text = format!("a long message from {from}:");
    let mut n = 0u32;
    while text.len() < 90_000 {
        text.push_str(&format!(" {n}"));
        n += 1;
    }
    text
}

/// The last text heard has to be `want`. Says where they part, not the
/// texts, which are long.
fn last_is(heard: &[String], want: &str) {
    let got = heard.last().map(String::as_str).unwrap_or_default();
    if got != want {
        let at = got
            .bytes()
            .zip(want.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        panic!(
            "the last text heard is not the one sent: {} bytes against {}, the same for the first {at}",
            got.len(),
            want.len()
        );
    }
}

fn strs(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| t.to_string()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reference_clients_join_and_follow_a_group_hushroom_runs() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let bob = world.reference_client("bob").await;

    // Hushroom makes the group and invites; the reference client reads the
    // welcome.
    let gid = alice
        .runtime
        .create_group(
            Some(&world.coordinator),
            "Interop",
            "made by Hushroom",
            vec![],
            None,
        )
        .await
        .unwrap()
        .gid;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&bob))
        .await
        .unwrap();
    let joined = world.join("bob").await;
    assert_eq!(joined["id"], json!(gid));
    assert_eq!(joined["metadata"]["name"], json!("Interop"));
    assert_eq!(joined["metadata"]["description"], json!("made by Hushroom"));
    assert_eq!(joined["metadata"]["adminPubkeys"], json!([alice.pubkey()]));
    assert_eq!(joined["epoch"], json!(alice.epoch(&gid)));

    // Messages each way, and who they say they are from.
    alice.say(&gid, "hello from hushroom").await;
    let synced = world.sync("bob").await;
    assert_eq!(texts_of(&synced), strs(&["hello from hushroom"]));
    assert_eq!(synced["messages"][0]["sender"], json!(alice.pubkey()));
    world.say("bob", "hello from the reference").await;
    assert_eq!(
        alice.heard(&gid).await,
        strs(&["hello from hushroom", "hello from the reference"])
    );
    let from_bob = alice.runtime.store_messages(&gid).unwrap();
    let from_bob = from_bob
        .iter()
        .find(|m| m.content == "hello from the reference")
        .unwrap();
    assert_eq!(from_bob.sender, bob);

    // Both give a message the same id, so a reaction names a message the
    // other side can find.
    let target = MessageTarget {
        id: from_bob.event_id.clone(),
        pubkey: from_bob.sender.clone(),
        kind: from_bob.kind,
        tags: from_bob.tags.clone(),
    };
    alice.runtime.send_react(&gid, &target, "+").await.unwrap();
    let synced = world.sync("bob").await;
    let held = synced["messages"].as_array().unwrap();
    let theirs = held
        .iter()
        .find(|m| m["content"] == json!("hello from the reference"))
        .unwrap();
    assert_eq!(
        theirs["id"],
        json!(from_bob.event_id),
        "the two sides disagree on a message's id"
    );
    let reaction = held
        .iter()
        .find(|m| m["kind"] == json!(KIND_REACTION))
        .unwrap();
    assert_eq!(reaction["content"], json!("+"));
    assert_eq!(reaction["sender"], json!(alice.pubkey()));
    let names_it = reaction["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tag| tag[0] == json!("e") && tag[1] == theirs["id"]);
    assert!(
        names_it,
        "the reaction does not name the message: {}",
        reaction["tags"]
    );

    // Messages too long for one relay event.
    let long_a = long_text("hushroom");
    let long_b = long_text("the reference");
    alice.say(&gid, &long_a).await;
    last_is(&world.heard("bob").await, &long_a);
    world.say("bob", &long_b).await;
    last_is(&alice.heard(&gid).await, &long_b);

    // A change Hushroom commits: the reference client follows it into the
    // next epoch and both still read each other there.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Renamed"), None)
        .await
        .unwrap();
    let synced = world.sync("bob").await;
    assert_eq!(synced["group"]["metadata"]["name"], json!("Renamed"));
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
    world.say("bob", "after the rename").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "after the rename");

    // A third member, so commits carry a path through a tree with more than
    // one level.
    let carol = world.reference_client("carol").await;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&carol))
        .await
        .unwrap();
    world.sync("bob").await;
    let joined = world.join("carol").await;
    assert_eq!(joined["epoch"], json!(alice.epoch(&gid)));
    world.say("carol", "carol here").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "carol here");
    assert_eq!(world.heard("bob").await.last().unwrap(), "carol here");
    alice.say(&gid, "to both of you").await;
    assert_eq!(world.heard("bob").await.last().unwrap(), "to both of you");
    assert_eq!(world.heard("carol").await.last().unwrap(), "to both of you");

    // Hushroom removes her: she learns it, and the two who stay go on.
    alice.runtime.remove_member(&gid, &carol).await.unwrap();
    assert_eq!(
        world.sync("carol").await["group"]["status"],
        json!("removed")
    );
    let synced = world.sync("bob").await;
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
    world.say("bob", "without carol").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "without carol");
    alice.say(&gid, "just us").await;
    assert_eq!(world.heard("bob").await.last().unwrap(), "just us");

    world.reference.ask("stop", json!({})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hushroom_joins_and_follows_a_group_the_reference_client_runs() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let bob = world.reference_client("bob").await;

    // The reference client makes the group and invites; Hushroom reads the
    // welcome.
    let made = world
        .reference
        .ask(
            "createGroup",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": {
                    "name": "From the reference",
                    "description": "made by the reference client",
                    "adminPubkeys": [bob, alice.pubkey()],
                },
            }),
        )
        .await;
    let add = |pubkey: String| {
        world.reference.ask(
            "addMember",
            json!({ "name": "bob", "alias": "g", "pubkey": pubkey }),
        )
    };
    add(alice.pubkey()).await;
    let gid = alice.join().await;
    assert_eq!(json!(gid), made["id"]);
    assert_eq!(alice.group_name(&gid), "From the reference");
    let group = alice.runtime.store_group(&gid).unwrap().unwrap();
    let metadata = group.metadata.unwrap();
    assert_eq!(
        metadata.description.as_deref(),
        Some("made by the reference client")
    );
    assert!(metadata.admin_pubkeys.contains(&bob));
    assert!(metadata.admin_pubkeys.contains(&alice.pubkey()));

    // Messages each way.
    world.say("bob", "hello from the reference").await;
    assert_eq!(alice.heard(&gid).await, strs(&["hello from the reference"]));
    alice.say(&gid, "hello from hushroom").await;
    assert_eq!(
        world.heard("bob").await,
        strs(&["hello from the reference", "hello from hushroom"])
    );
    let long_b = long_text("the reference");
    world.say("bob", &long_b).await;
    last_is(&alice.heard(&gid).await, &long_b);

    // A change the reference client commits.
    let renamed = world
        .reference
        .ask(
            "updateMetadata",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": {
                    "name": "Renamed by the reference",
                    "description": "made by the reference client",
                    "adminPubkeys": [bob, alice.pubkey()],
                },
            }),
        )
        .await;
    alice.heard(&gid).await;
    assert_eq!(alice.group_name(&gid), "Renamed by the reference");
    assert_eq!(json!(alice.epoch(&gid)), renamed["epoch"]);
    alice.say(&gid, "after the rename").await;
    assert_eq!(world.heard("bob").await.last().unwrap(), "after the rename");

    // The reference client adds a third member.
    let carol = world.reference_client("carol").await;
    add(carol.clone()).await;
    world.join("carol").await;
    world.say("carol", "carol here").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "carol here");
    alice.say(&gid, "welcome, carol").await;
    assert_eq!(world.heard("carol").await.last().unwrap(), "welcome, carol");
    assert_eq!(world.heard("bob").await.last().unwrap(), "welcome, carol");

    // Hushroom, an admin here too, adds a fourth: its commit has to hold for
    // members it did not invite.
    let dave = world.reference_client("dave").await;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&dave))
        .await
        .unwrap();
    world.sync("bob").await;
    world.sync("carol").await;
    let joined = world.join("dave").await;
    assert_eq!(joined["epoch"], json!(alice.epoch(&gid)));
    world.say("dave", "dave here").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "dave here");
    assert_eq!(world.heard("bob").await.last().unwrap(), "dave here");
    assert_eq!(world.heard("carol").await.last().unwrap(), "dave here");

    // The reference client removes one; Hushroom follows, and renames the
    // group in the epoch after.
    world
        .reference
        .ask(
            "removeMember",
            json!({ "name": "bob", "alias": "g", "pubkey": carol }),
        )
        .await;
    alice.heard(&gid).await;
    alice
        .runtime
        .update_group_metadata(&gid, Some("Renamed by Hushroom"), None)
        .await
        .unwrap();
    for name in ["bob", "dave"] {
        let synced = world.sync(name).await;
        assert_eq!(
            synced["group"]["metadata"]["name"],
            json!("Renamed by Hushroom")
        );
        assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
    }
    world.say("dave", "three of us").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "three of us");

    // And removes Hushroom: it learns it is out.
    world
        .reference
        .ask(
            "removeMember",
            json!({ "name": "bob", "alias": "g", "pubkey": alice.pubkey() }),
        )
        .await;
    alice.runtime.catch_up_group(&gid).await.unwrap();
    let group = alice.runtime.store_group(&gid).unwrap().unwrap();
    assert_ne!(
        group.status, "active",
        "Hushroom did not notice its removal"
    );

    world.reference.ask("stop", json!({})).await;
}

/// Once both members under one branch of the tree have left, a commit's path
/// skips a node in its middle (RFC 9420 section 7.4, the filtered direct
/// path). The two sides have to derive the same secrets across that gap, as
/// committer, as receiver, and as someone who joins through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commits_agree_across_an_empty_branch_of_the_tree() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let mut pubkeys = Vec::new();
    for name in ["bob", "carol", "dave", "erin"] {
        pubkeys.push(world.reference_client(name).await);
    }
    let (bob, carol, dave) = (pubkeys[0].clone(), pubkeys[1].clone(), pubkeys[2].clone());

    // Five leaves in order: Alice, Bob, Carol, Dave, Erin. Bob is an admin so
    // that the reference client commits as well.
    let gid = alice
        .runtime
        .create_group(
            Some(&world.coordinator),
            "Five",
            "",
            vec![bob.clone()],
            None,
        )
        .await
        .unwrap()
        .gid;
    for (name, pubkey) in ["bob", "carol", "dave", "erin"].into_iter().zip(&pubkeys) {
        alice
            .runtime
            .invite_members(&gid, std::slice::from_ref(pubkey))
            .await
            .unwrap();
        world.join(name).await;
    }
    alice.say(&gid, "all five").await;
    for name in ["bob", "carol", "dave", "erin"] {
        assert_eq!(world.heard(name).await, strs(&["all five"]));
    }

    // Carol and Dave leave: the branch that held them is empty, and it lies
    // between Alice's and Bob's leaves and the root.
    alice.runtime.remove_member(&gid, &carol).await.unwrap();
    alice.runtime.remove_member(&gid, &dave).await.unwrap();
    world.agree(&["bob", "erin"], &alice.epoch(&gid)).await;

    // Hushroom commits across the gap; the reference clients follow.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Three"), None)
        .await
        .unwrap();
    world.agree(&["bob", "erin"], &alice.epoch(&gid)).await;
    world.say("erin", "after hushroom's commit").await;
    assert_eq!(
        alice.heard(&gid).await.last().unwrap(),
        "after hushroom's commit"
    );

    // The reference client commits across it; Hushroom follows.
    let renamed = world
        .reference
        .ask(
            "updateMetadata",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": { "name": "Three still", "adminPubkeys": [alice.pubkey(), bob] },
            }),
        )
        .await;
    alice.heard(&gid).await;
    assert_eq!(alice.group_name(&gid), "Three still");
    assert_eq!(json!(alice.epoch(&gid)), renamed["epoch"]);
    alice.say(&gid, "after the reference's commit").await;
    for name in ["bob", "erin"] {
        assert_eq!(
            world.heard(name).await.last().unwrap(),
            "after the reference's commit"
        );
    }

    // Each side adds someone into the empty branch; the newcomer's welcome
    // carries a secret for a path that crosses it.
    let frank = world.reference_client("frank").await;
    alice.runtime.invite_members(&gid, &[frank]).await.unwrap();
    let joined = world.join("frank").await;
    assert_eq!(joined["epoch"], json!(alice.epoch(&gid)));
    let grace = world.hushroom("Grace").await;
    world
        .reference
        .ask(
            "addMember",
            json!({ "name": "bob", "alias": "g", "pubkey": grace.pubkey() }),
        )
        .await;
    assert_eq!(grace.join().await, gid);
    alice.heard(&gid).await;
    assert_eq!(grace.epoch(&gid), alice.epoch(&gid));

    world.say("frank", "frank here").await;
    grace.say(&gid, "grace here").await;
    for name in ["bob", "erin", "frank"] {
        let heard = world.heard(name).await;
        assert_eq!(
            heard[heard.len() - 2..],
            strs(&["frank here", "grace here"]),
            "{name}"
        );
    }
    for hushroom in [&alice, &grace] {
        let heard = hushroom.heard(&gid).await;
        assert_eq!(
            heard[heard.len() - 2..],
            strs(&["frank here", "grace here"])
        );
    }

    world.reference.ask("stop", json!({})).await;
}

/// A last-resort key package is not used up by an invitation, so each side
/// has to read the other's and be able to join through it more than once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_last_resort_key_package_serves_more_than_one_invitation() {
    let Some(world) = World::start().await else {
        return;
    };
    let ask = |cmd: &'static str, alias: &str, extra: Value| {
        let mut request = json!({ "name": "bob", "alias": alias });
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        world.reference.ask(cmd, request)
    };
    // Hushroom publishes only a last-resort key package. The reference
    // client is given only one here as well.
    let alice = world.hushroom("Alice").await;
    let made = world
        .reference
        .ask("session", json!({ "name": "bob" }))
        .await;
    let bob = made["pubkey"].as_str().unwrap().to_string();
    world
        .reference
        .ask(
            "genKeyPackage",
            json!({ "name": "bob", "lastResort": true }),
        )
        .await;

    // Hushroom invites the reference client twice.
    for alias in ["first", "second"] {
        let gid = alice
            .runtime
            .create_group(Some(&world.coordinator), alias, "", vec![], None)
            .await
            .unwrap()
            .gid;
        alice
            .runtime
            .invite_members(&gid, std::slice::from_ref(&bob))
            .await
            .unwrap();
        let joined = ask("join", alias, json!({})).await;
        assert_eq!(joined["id"], json!(gid));
        alice.say(&gid, "from hushroom").await;
        ask("send", alias, json!({ "text": "from the reference" })).await;
        let synced = ask("sync", alias, json!({})).await;
        assert_eq!(synced["issues"], json!([]));
        assert_eq!(
            texts_of(&synced),
            strs(&["from hushroom", "from the reference"])
        );
        assert_eq!(
            alice.heard(&gid).await,
            strs(&["from hushroom", "from the reference"])
        );
    }

    // The reference client invites Hushroom twice.
    for alias in ["third", "fourth"] {
        let metadata = json!({ "metadata": { "name": alias, "adminPubkeys": [bob] } });
        let made = ask("createGroup", alias, metadata).await;
        ask("addMember", alias, json!({ "pubkey": alice.pubkey() })).await;
        let gid = alice.join().await;
        assert_eq!(json!(gid), made["id"]);
        ask("send", alias, json!({ "text": "from the reference" })).await;
        assert_eq!(alice.heard(&gid).await, strs(&["from the reference"]));
        alice.say(&gid, "from hushroom").await;
        let synced = ask("sync", alias, json!({})).await;
        assert_eq!(synced["issues"], json!([]));
        assert_eq!(
            texts_of(&synced),
            strs(&["from the reference", "from hushroom"])
        );
    }

    world.reference.ask("stop", json!({})).await;
}

/// Waits until `seen` holds, asking again every so often; fails if it never
/// does.
/// Hushroom makes a reference client an admin, and the reference client
/// then acts as one: it adds a member, and takes Hushroom off the list of
/// admins. Each side follows the other's change, and Hushroom, once no
/// admin, makes none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reference_client_acts_as_the_admin_hushroom_made_it() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("alice").await;
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(Some(&world.coordinator), "Admins", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&bob))
        .await
        .unwrap();
    world.join("bob").await;

    // The reference client reads the change as its own kind of metadata:
    // the list it holds is the one Hushroom wrote, and the name is kept.
    alice
        .runtime
        .set_member_admin(&gid, &bob, true)
        .await
        .unwrap();
    let synced = world.sync("bob").await;
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
    assert_eq!(
        synced["group"]["metadata"]["adminPubkeys"],
        json!([alice.pubkey(), bob])
    );
    assert_eq!(synced["group"]["metadata"]["name"], json!("Admins"));

    // Now an admin, it adds a member, and Hushroom follows its commit.
    let carol = world.reference_client("carol").await;
    world
        .reference
        .ask(
            "addMember",
            json!({ "name": "bob", "alias": "g", "pubkey": carol }),
        )
        .await;
    let joined = world.join("carol").await;
    world.say("carol", "carol here").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "carol here");
    assert_eq!(json!(alice.epoch(&gid)), joined["epoch"]);

    // It takes Hushroom off the list. Hushroom follows that too, and from
    // then on changes nothing, where the others would refuse it.
    let changed = world
        .reference
        .ask(
            "updateMetadata",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": { "name": "Admins", "adminPubkeys": [bob] },
            }),
        )
        .await;
    alice.heard(&gid).await;
    assert_eq!(json!(alice.epoch(&gid)), changed["epoch"]);
    let group = alice.runtime.store_group(&gid).unwrap().unwrap();
    assert_eq!(group.metadata.unwrap().admin_pubkeys, vec![bob.clone()]);
    let refused = alice
        .runtime
        .set_member_admin(&gid, &carol, true)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("Only group admins"),
        "{refused}"
    );
    assert_eq!(json!(alice.epoch(&gid)), changed["epoch"]);

    alice.say(&gid, "one group still").await;
    for name in ["bob", "carol"] {
        assert_eq!(world.heard(name).await.last().unwrap(), "one group still");
    }
    world.reference.ask("stop", json!({})).await;
}

/// A group Hushroom made with one reference client in it, both of them
/// admins, so either may change it.
async fn two_admins(world: &World, alice: &Hushroom) -> (String, String) {
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(
            Some(&world.coordinator),
            "Before",
            "",
            vec![bob.clone()],
            None,
        )
        .await
        .unwrap()
        .gid;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&bob))
        .await
        .unwrap();
    world.join("bob").await;
    (gid, bob)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hushrooms_commit_gives_way_to_a_reference_commit_sequenced_first() {
    let Some(world) = World::start().await else {
        return;
    };
    let gate = Gate::new(world.way_out());
    let alice = world.hushroom_through("Alice", gate.clone()).await;
    let (gid, bob) = two_admins(&world, &alice).await;
    let before: u64 = alice.epoch(&gid).parse().unwrap();

    // Hushroom has read the stream and made its commit, which waits at the
    // gate: the catch-up is one request and the commit is the next.
    gate.hold_after(1);
    let renaming = tokio::spawn({
        let runtime = alice.runtime.clone();
        let gid = gid.clone();
        async move {
            runtime
                .update_group_metadata(&gid, Some("Hushroom's name"), None)
                .await
        }
    });
    gate.held().await;

    // The reference client commits from the same epoch and is sequenced
    // first.
    let theirs = world
        .reference
        .ask(
            "updateMetadata",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": { "name": "The reference's name", "adminPubkeys": [alice.pubkey(), bob] },
            }),
        )
        .await;
    assert_eq!(theirs["epoch"], json!((before + 1).to_string()));

    // Hushroom's commit lands second. It is told so, takes its own change
    // back and follows the one the group took.
    gate.let_go();
    let lost = renaming.await.unwrap().unwrap_err();
    assert!(
        lost.to_string()
            .contains("Someone else changed the group first"),
        "{lost}"
    );
    assert_eq!(alice.group_name(&gid), "The reference's name");
    assert_eq!(alice.epoch(&gid), (before + 1).to_string());
    assert!(!alice.is_stale(&gid));

    // The reference client reads past the commit that lost, and the two
    // still read each other.
    let synced = world.sync("bob").await;
    assert_eq!(synced["group"]["epoch"], json!((before + 1).to_string()));
    assert_eq!(
        synced["group"]["metadata"]["name"],
        json!("The reference's name")
    );
    alice.say(&gid, "from hushroom, after losing").await;
    assert_eq!(
        world.heard("bob").await.last().unwrap(),
        "from hushroom, after losing"
    );
    world.say("bob", "from the reference, after winning").await;
    assert_eq!(
        alice.heard(&gid).await.last().unwrap(),
        "from the reference, after winning"
    );

    // And Hushroom can change the group again from where it now stands.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Hushroom's name"), None)
        .await
        .unwrap();
    let synced = world.sync("bob").await;
    assert_eq!(
        synced["group"]["metadata"]["name"],
        json!("Hushroom's name")
    );
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));

    world.reference.ask("stop", json!({})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reference_commit_sequenced_second_is_passed_over() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let (gid, bob) = two_admins(&world, &alice).await;
    // Someone who only watches: a reference client that reads the stream in
    // the order the coordinator gave it.
    let carol = world.reference_client("carol").await;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&carol))
        .await
        .unwrap();
    world.sync("bob").await;
    world.join("carol").await;
    let before: u64 = alice.epoch(&gid).parse().unwrap();

    // Hushroom's commit is sequenced first. The reference client commits
    // from the epoch before it, not having read the stream since.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Hushroom's name"), None)
        .await
        .unwrap();
    let read_to = alice.read_to(&gid);
    world
        .reference
        .ask(
            "updateMetadataBehind",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": { "name": "The reference's name", "adminPubkeys": [alice.pubkey(), bob] },
            }),
        )
        .await;

    // Hushroom reads the late commit and stays where the group is: nothing
    // is undone, nothing is called unreadable.
    alice.heard(&gid).await;
    assert!(
        alice.read_to(&gid) > read_to,
        "the late commit never reached the stream"
    );
    assert_eq!(alice.group_name(&gid), "Hushroom's name");
    assert_eq!(alice.epoch(&gid), (before + 1).to_string());
    assert_eq!(alice.said(&gid, UNREADABLE_NOTICE), 0);
    assert!(!alice.is_stale(&gid));
    let changes = alice.runtime.store_messages(&gid).unwrap();
    let undone = changes
        .iter()
        .filter(|m| m.event_id.starts_with(CHANGE_NOTICE_EVENT_PREFIX))
        .count();
    assert_eq!(undone, 0, "a change was reported lost or undone");

    // The one who watched followed the same commit, and reads Hushroom.
    let synced = world.sync("carol").await;
    assert_eq!(synced["group"]["epoch"], json!((before + 1).to_string()));
    assert_eq!(
        synced["group"]["metadata"]["name"],
        json!("Hushroom's name")
    );
    alice.say(&gid, "to those who followed").await;
    assert_eq!(
        world.heard("carol").await.last().unwrap(),
        "to those who followed"
    );
    world.say("carol", "carol followed").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "carol followed");

    // At the commit this is tested against, the reference client that came
    // second keeps its own commit and goes on alone from it, with nothing
    // said. What it sends from there no one in the group can open, and
    // Hushroom says so, once.
    world.say("bob", "from a branch of his own").await;
    alice.heard(&gid).await;
    assert_eq!(alice.said(&gid, UNREADABLE_NOTICE), 1);
    assert!(alice.is_stale(&gid));

    // The spec leaves the one left behind to a new invitation. Hushroom
    // removes him and invites him again, and he is back with the group.
    alice.runtime.remove_member(&gid, &bob).await.unwrap();
    world
        .reference
        .ask("genKeyPackage", json!({ "name": "bob" }))
        .await;
    alice
        .runtime
        .invite_members(&gid, std::slice::from_ref(&bob))
        .await
        .unwrap();
    let back = world.join("bob").await;
    assert_eq!(back["epoch"], json!(alice.epoch(&gid)));
    assert_eq!(back["metadata"]["name"], json!("Hushroom's name"));
    alice.say(&gid, "welcome back").await;
    assert_eq!(world.heard("bob").await.last().unwrap(), "welcome back");
    world.say("bob", "back with you").await;
    assert_eq!(alice.heard(&gid).await.last().unwrap(), "back with you");
    assert!(!alice.is_stale(&gid));

    world.reference.ask("stop", json!({})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_side_opens_the_files_the_other_sends() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let (gid, _bob) = two_admins(&world, &alice).await;
    // Not text, and long enough to span many cipher blocks.
    let picture: Vec<u8> = (0..70_000u32).map(|n| (n * 31 % 251) as u8).collect();
    let note = b"a small file from the reference client".to_vec();

    // Hushroom sends a file; the reference client fetches and opens it.
    let sent = alice
        .runtime
        .send_media(
            &gid,
            "picture.png",
            "image/png",
            &picture,
            "look",
            None,
            None,
        )
        .await
        .unwrap();
    let synced = world.sync("bob").await;
    let theirs = synced["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(sent.event_id))
        .expect("the reference client did not take the message in");
    assert_eq!(theirs["content"], json!("look"));
    let read = world
        .reference
        .ask(
            "readMedia",
            json!({ "name": "bob", "alias": "g", "cursor": theirs["cursor"] }),
        )
        .await;
    assert_eq!(
        B64.decode(read["base64"].as_str().unwrap()).unwrap(),
        picture
    );
    assert_eq!(read["metadata"]["mime"], json!("image/png"));
    assert_eq!(read["metadata"]["filename"], json!("picture.png"));

    // The reference client sends one; Hushroom fetches and opens it.
    let send = |filename: &'static str, bytes: &[u8]| {
        let request = json!({
            "name": "bob",
            "alias": "g",
            "base64": B64.encode(bytes),
            "mime": "text/plain",
            "filename": filename,
            "caption": "a note",
        });
        async { world.reference.ask("sendMedia", request).await }
    };
    // What Hushroom holds of a file message: what it says of the file, and
    // the key kept beside it.
    let held = |id: &Value, filename: &str| {
        let rows = alice.runtime.store_messages(&gid).unwrap();
        let row = rows
            .into_iter()
            .find(|m| json!(m.event_id) == *id)
            .expect("Hushroom did not take the message in");
        assert_eq!(row.content, "a note");
        let imeta = Imeta::find(&row.tags).expect("the message names no file");
        assert_eq!(imeta.mime, "text/plain");
        assert_eq!(imeta.filename, filename);
        (imeta, row.media_key.expect("no key was kept for the file"))
    };
    let first = send("note.txt", &note).await;
    alice.heard(&gid).await;
    let (imeta, key) = held(&first["id"], "note.txt");
    assert_eq!(
        alice.runtime.download_media(&imeta, &key).await.unwrap(),
        note
    );

    // The key that opens a file is its epoch's. A file that arrived in one
    // epoch and is first fetched in a later one still opens, with the key
    // kept beside its message.
    let later = b"sent before the group moved on, opened after".to_vec();
    let second = send("later.txt", &later).await;
    alice.heard(&gid).await;
    alice
        .runtime
        .update_group_metadata(&gid, Some("After"), None)
        .await
        .unwrap();
    world.sync("bob").await;
    let (imeta, key) = held(&second["id"], "later.txt");
    assert_eq!(
        alice.runtime.download_media(&imeta, &key).await.unwrap(),
        later
    );

    world.reference.ask("stop", json!({})).await;
}

async fn eventually<F, Fut>(what: &str, mut seen: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..300 {
        if seen().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_follow_the_live_stream() {
    let Some(world) = World::start().await else {
        return;
    };
    let alice = world.hushroom("Alice").await;
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(Some(&world.coordinator), "Live", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice.runtime.invite_members(&gid, &[bob]).await.unwrap();
    world.join("bob").await;

    // From here neither side asks for messages: each has the coordinator's
    // stream open and reads what it pushes.
    let stream = alice
        .runtime
        .start_stream_loop(world.coordinator.clone())
        .await
        .unwrap();
    world
        .reference
        .ask("watch", json!({ "name": "bob", "alias": "g" }))
        .await;
    let bob_holds = || async {
        world
            .reference
            .ask("messages", json!({ "name": "bob", "alias": "g" }))
            .await
    };

    alice.say(&gid, "live from hushroom").await;
    eventually("the reference client reads a pushed message", || async {
        texts_of(&bob_holds().await).contains(&"live from hushroom".to_string())
    })
    .await;
    world.say("bob", "live from the reference").await;
    eventually("Hushroom reads a pushed message", || async {
        alice
            .texts(&gid)
            .contains(&"live from the reference".to_string())
    })
    .await;

    // Records longer than one chunk of the stream.
    let long_a = long_text("hushroom");
    let long_b = long_text("the reference");
    alice.say(&gid, &long_a).await;
    eventually(
        "the reference client reads a long pushed message",
        || async { texts_of(&bob_holds().await).contains(&long_a) },
    )
    .await;
    world.say("bob", &long_b).await;
    eventually("Hushroom reads a long pushed message", || async {
        alice.texts(&gid).contains(&long_b)
    })
    .await;

    // A commit arrives over the stream as well.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Still live"), None)
        .await
        .unwrap();
    eventually("the reference client follows a pushed commit", || async {
        bob_holds().await["group"]["metadata"]["name"] == json!("Still live")
    })
    .await;
    world.say("bob", "in the next epoch").await;
    eventually("Hushroom reads a message from the next epoch", || async {
        alice.texts(&gid).contains(&"in the next epoch".to_string())
    })
    .await;
    assert_eq!(bob_holds().await["issues"], json!([]));

    stream.abort();
    world.reference.ask("stop", json!({})).await;
}

/// A reference client publishes its groups for its other devices (Cordn
/// multi-device): its documents sealed to the account's own key and a tip
/// without a document key, behind a `naddr::nsec` pairing code. Hushroom,
/// signed in as the same account, pairs with that code, takes the group in,
/// reads and sends in it, moves forward with the reference client's next
/// commit, and stops following the group when the reference client puts it
/// away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hushroom_takes_in_the_groups_a_reference_device_publishes() {
    let Some(world) = World::start().await else {
        return;
    };
    let bob = world.hushroom("Bob").await;
    let alice = world.reference_client("alice").await;
    let metadata =
        |name: &str| json!({ "name": name, "description": "", "adminPubkeys": [alice.clone()] });
    let made = world
        .reference
        .ask(
            "createGroup",
            json!({ "name": "alice", "alias": "g", "metadata": metadata("Shared") }),
        )
        .await;
    world
        .reference
        .ask(
            "addMember",
            json!({ "name": "alice", "alias": "g", "pubkey": bob.pubkey() }),
        )
        .await;
    let gid = bob.join().await;
    assert_eq!(json!(gid), made["id"]);
    world.say("alice", "before pairing").await;
    assert_eq!(bob.heard(&gid).await, strs(&["before pairing"]));
    let at = world.sync("alice").await["group"]["epoch"].clone();

    let publish = |aliases: Vec<&str>, removed: Option<Value>| {
        let mut request = json!({ "name": "alice", "aliases": aliases, "tipRelay": world.relay });
        if let Some(removed) = removed {
            request["removed"] = removed;
        }
        world.reference.ask("mdPublish", request)
    };
    let published = publish(vec!["g"], None).await;
    let dir = tempfile::tempdir().unwrap();
    let laptop = Hushroom {
        runtime: AccountRuntime::login_secret(
            dir.path(),
            published["privateKey"].as_str().unwrap(),
            TransportOverride::Fixed(Arc::new(world.way_out())),
        )
        .unwrap(),
        _dir: dir,
    };
    assert_eq!(laptop.pubkey(), alice);
    laptop
        .runtime
        .pair_multi_device(published["connection"].as_str().unwrap())
        .await
        .unwrap();
    let cfg = laptop.runtime.md_config().unwrap();
    assert!(cfg.owner_sealed, "the reference tip has no document key");

    // The group, as the reference device has it, with no invitation.
    let seeded = laptop
        .runtime
        .store_group(&gid)
        .unwrap()
        .expect("the reference device's group came");
    assert_eq!(seeded.coordinator_pubkey, world.coordinator);
    assert_eq!(json!(laptop.epoch(&gid)), at);
    assert_eq!(laptop.group_name(&gid), "Shared");

    // It reads what comes after the document, and sends as Alice.
    bob.say(&gid, "from bob").await;
    assert_eq!(laptop.heard(&gid).await, strs(&["from bob"]));
    laptop.say(&gid, "from the laptop").await;
    last_is(&bob.heard(&gid).await, "from the laptop");

    // The reference device commits; its next document moves the laptop on.
    world
        .reference
        .ask(
            "updateMetadata",
            json!({ "name": "alice", "alias": "g", "metadata": metadata("Renamed") }),
        )
        .await;
    let at = world.sync("alice").await["group"]["epoch"].clone();
    publish(vec!["g"], None).await;
    let taken = laptop.runtime.reconcile_tip().await.unwrap();
    assert_eq!(taken.advanced, vec![gid.clone()], "{taken:?}");
    assert_eq!(json!(laptop.epoch(&gid)), at);
    assert_eq!(laptop.group_name(&gid), "Renamed");
    bob.heard(&gid).await;
    assert_eq!(bob.group_name(&gid), "Renamed");
    bob.say(&gid, "after the rename").await;
    last_is(&laptop.heard(&gid).await, "after the rename");
    laptop.say(&gid, "the laptop, renamed").await;
    last_is(&bob.heard(&gid).await, "the laptop, renamed");

    // The reference device puts the group away.
    let epoch: u64 = at.as_str().unwrap().parse().unwrap();
    publish(vec![], Some(json!([{ "gid": gid, "epoch": epoch }]))).await;
    let taken = laptop.runtime.reconcile_tip().await.unwrap();
    assert_eq!(taken.dropped, vec![gid.clone()], "{taken:?}");
    assert_eq!(
        laptop.runtime.store_group(&gid).unwrap().unwrap().status,
        "left"
    );
}

/// Hushroom publishes its groups for the account's other devices, and the
/// reference client, as one of them, reads them (Cordn multi-device): with
/// the reference's tip, which has no document key, Hushroom seals its
/// documents to the account's own key as the reference does. The reference
/// device seeds the group from Hushroom's state, written for ts-mls, sends
/// in it, and moves forward with Hushroom's next commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reference_device_takes_in_the_groups_hushroom_publishes() {
    let Some(world) = World::start().await else {
        return;
    };
    let keys = hushroom_cordn::nostr::NostrKeys::generate();
    let dir = tempfile::tempdir().unwrap();
    CordnStore::open(dir.path())
        .unwrap()
        .set_blossom_servers(std::slice::from_ref(&world.media))
        .unwrap();
    let runtime = AccountRuntime::login_secret(
        dir.path(),
        &keys.secret_hex(),
        TransportOverride::Fixed(Arc::new(world.way_out())),
    )
    .unwrap();
    runtime
        .add_coordinator(
            &world.coordinator,
            Some("Reference"),
            vec![world.relay.clone()],
            true,
        )
        .unwrap();
    runtime
        .reconcile_key_packages(&world.coordinator)
        .await
        .unwrap();
    let alice = Hushroom { runtime, _dir: dir };
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(Some(&world.coordinator), "Shared", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice.runtime.invite_members(&gid, &[bob]).await.unwrap();
    world.join("bob").await;
    alice.say(&gid, "before pairing").await;

    // A reference device of Alice's makes the tip; Hushroom pairs with its
    // code, which publishes Hushroom's group into it.
    let device = |name: &str| {
        world.reference.ask(
            "session",
            json!({ "name": name, "privateKey": keys.secret_hex() }),
        )
    };
    device("alice-tip").await;
    let made = world
        .reference
        .ask(
            "mdPublish",
            json!({ "name": "alice-tip", "aliases": [], "tipRelay": world.relay }),
        )
        .await;
    let connection = made["connection"].as_str().unwrap().to_string();
    alice.runtime.pair_multi_device(&connection).await.unwrap();
    assert!(alice.runtime.md_config().unwrap().owner_sealed);

    // Another reference device of Alice's reads it.
    device("alice-phone").await;
    let take = || {
        world.reference.ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
    };
    let taken = take().await;
    assert_eq!(taken["groups"][0]["gid"], json!(gid), "{taken}");
    assert_eq!(taken["groups"][0]["outcome"], json!("seeded"), "{taken}");
    let alias = taken["groups"][0]["alias"].as_str().unwrap().to_string();
    let send = |text: &str| {
        world.reference.ask(
            "send",
            json!({ "name": "alice-phone", "alias": alias, "text": text }),
        )
    };
    send("from the phone").await;
    last_is(&world.heard("bob").await, "from the phone");
    last_is(&alice.heard(&gid).await, "from the phone");

    // Hushroom renames and publishes; the phone moves forward with it.
    alice
        .runtime
        .update_group_metadata(&gid, Some("Renamed"), None)
        .await
        .unwrap();
    alice.runtime.catch_up_group(&gid).await.unwrap();
    let sent = alice.runtime.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    let taken = take().await;
    assert_eq!(
        taken["groups"][0]["outcome"],
        json!("fast-forwarded"),
        "{taken}"
    );
    let synced = world
        .reference
        .ask("sync", json!({ "name": "alice-phone", "alias": alias }))
        .await;
    assert_eq!(synced["group"]["metadata"]["name"], json!("Renamed"));
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
    send("the phone, renamed").await;
    last_is(&world.heard("bob").await, "the phone, renamed");
    last_is(&alice.heard(&gid).await, "the phone, renamed");
}

#[tokio::test]
async fn each_side_reads_through_the_others_commit_points() {
    let Some(world) = World::start().await else {
        return;
    };
    let keys = hushroom_cordn::nostr::NostrKeys::generate();
    let dir = tempfile::tempdir().unwrap();
    CordnStore::open(dir.path())
        .unwrap()
        .set_blossom_servers(std::slice::from_ref(&world.media))
        .unwrap();
    let runtime = AccountRuntime::login_secret(
        dir.path(),
        &keys.secret_hex(),
        TransportOverride::Fixed(Arc::new(world.way_out())),
    )
    .unwrap();
    runtime
        .add_coordinator(
            &world.coordinator,
            Some("Reference"),
            vec![world.relay.clone()],
            true,
        )
        .unwrap();
    runtime
        .reconcile_key_packages(&world.coordinator)
        .await
        .unwrap();
    let alice = Hushroom { runtime, _dir: dir };
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(Some(&world.coordinator), "Shared", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice.runtime.invite_members(&gid, &[bob]).await.unwrap();
    world.join("bob").await;

    // Hushroom and a reference phone of Alice's share a tip.
    let device = |name: &str| {
        world.reference.ask(
            "session",
            json!({ "name": name, "privateKey": keys.secret_hex() }),
        )
    };
    device("alice-tip").await;
    let made = world
        .reference
        .ask(
            "mdPublish",
            json!({ "name": "alice-tip", "aliases": [], "tipRelay": world.relay }),
        )
        .await;
    let connection = made["connection"].as_str().unwrap().to_string();
    alice.runtime.pair_multi_device(&connection).await.unwrap();
    device("alice-phone").await;
    let taken = world
        .reference
        .ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
        .await;
    let alias = taken["groups"][0]["alias"].as_str().unwrap().to_string();

    // Hushroom commits twice, Bob speaking after each, and publishes once:
    // the phone reads both through Hushroom's commit points.
    for (name, said) in [("One", "after one"), ("Two", "after two")] {
        alice
            .runtime
            .update_group_metadata(&gid, Some(name), None)
            .await
            .unwrap();
        world.sync("bob").await;
        world.say("bob", said).await;
        alice.runtime.catch_up_group(&gid).await.unwrap();
    }
    alice.runtime.publish_multi_device().await.unwrap();
    let caught = world
        .reference
        .ask(
            "mdCatchUp",
            json!({ "name": "alice-phone", "alias": alias, "connection": connection, "tipRelay": world.relay }),
        )
        .await;
    assert_eq!(caught["steps"].as_array().unwrap().len(), 2, "{caught}");
    let read: Vec<&str> = caught["received"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == json!(KIND_TEXT))
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(read, ["after one", "after two"], "{caught}");
    assert_eq!(caught["issues"], json!([]), "{caught}");
    assert_eq!(caught["group"]["epoch"], json!(alice.epoch(&gid)));

    // The phone commits, Bob speaks, the phone reads it and publishes into
    // the same tip: Hushroom reads Bob through the phone's commit point.
    world
        .reference
        .ask(
            "updateMetadata",
            json!({ "name": "alice-phone", "alias": alias, "metadata": { "name": "Three" } }),
        )
        .await;
    world.sync("bob").await;
    world.say("bob", "after three").await;
    world
        .reference
        .ask("sync", json!({ "name": "alice-phone", "alias": alias }))
        .await;
    world
        .reference
        .ask(
            "mdPublish",
            json!({ "name": "alice-phone", "aliases": [alias], "tipRelay": world.relay, "connection": connection }),
        )
        .await;
    let taken = alice.runtime.reconcile_tip().await.unwrap();
    assert_eq!(taken.advanced, vec![gid.clone()], "{taken:?}");
    assert!(alice.texts(&gid).contains(&"after three".to_string()));
    let notices = alice
        .runtime
        .store_messages(&gid)
        .unwrap()
        .iter()
        .filter(|m| m.event_id.starts_with(UNREADABLE_EVENT_PREFIX))
        .count();
    assert_eq!(notices, 0);
    // In step afterwards, both ways.
    world.say("bob", "last").await;
    last_is(&alice.heard(&gid).await, "last");
}

/// A Hushroom device and a reference phone of one account, in a group with
/// a reference Bob, sharing a tip; Hushroom reaches the coordinator through
/// `gate`. Gives Hushroom, the group, the pairing code and the phone's alias.
async fn alice_on_two_devices(
    world: &World,
    gate: Arc<dyn ContextVmTransport>,
) -> (Hushroom, String, String, String) {
    let keys = hushroom_cordn::nostr::NostrKeys::generate();
    let dir = tempfile::tempdir().unwrap();
    CordnStore::open(dir.path())
        .unwrap()
        .set_blossom_servers(std::slice::from_ref(&world.media))
        .unwrap();
    let runtime = AccountRuntime::login_secret(
        dir.path(),
        &keys.secret_hex(),
        TransportOverride::Fixed(gate),
    )
    .unwrap();
    runtime
        .add_coordinator(
            &world.coordinator,
            Some("Reference"),
            vec![world.relay.clone()],
            true,
        )
        .unwrap();
    runtime
        .reconcile_key_packages(&world.coordinator)
        .await
        .unwrap();
    let alice = Hushroom { runtime, _dir: dir };
    let bob = world.reference_client("bob").await;
    let gid = alice
        .runtime
        .create_group(Some(&world.coordinator), "Shared", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice.runtime.invite_members(&gid, &[bob]).await.unwrap();
    world.join("bob").await;
    for name in ["alice-tip", "alice-phone"] {
        world
            .reference
            .ask(
                "session",
                json!({ "name": name, "privateKey": keys.secret_hex() }),
            )
            .await;
    }
    let made = world
        .reference
        .ask(
            "mdPublish",
            json!({ "name": "alice-tip", "aliases": [], "tipRelay": world.relay }),
        )
        .await;
    let connection = made["connection"].as_str().unwrap().to_string();
    alice.runtime.pair_multi_device(&connection).await.unwrap();
    let taken = world
        .reference
        .ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
        .await;
    let alias = taken["groups"][0]["alias"].as_str().unwrap().to_string();
    (alice, gid, connection, alias)
}

impl Hushroom {
    /// The epoch fingerprint of Hushroom's state of the group (Cordn
    /// multi-device 10), as the reference client writes it.
    fn fingerprint(&self, gid: &str) -> String {
        let record = self.runtime.store_group(gid).unwrap().unwrap();
        hushroom_cordn::mls::codecs::CordnGroup::restore_snapshot(&record.state_bytes)
            .unwrap()
            .epoch_fingerprint()
    }
}

/// Hushroom and a reference phone of the same account rename the group
/// from one epoch; the coordinator takes Hushroom's first, or the phone's.
/// Both devices, and Bob, end on the state of the one it took first.
async fn two_devices_race(hushroom_first: bool) {
    let Some(world) = World::start().await else {
        return;
    };
    let gate = Gate::new(world.way_out());
    let (alice, gid, connection, alias) = alice_on_two_devices(&world, gate.clone()).await;
    let before: u64 = alice.epoch(&gid).parse().unwrap();
    let phone_renames = || {
        world.reference.ask(
            "updateMetadata",
            json!({ "name": "alice-phone", "alias": alias, "metadata": { "name": "The phone's name" } }),
        )
    };
    let phone_publishes = || {
        world.reference.ask(
            "mdPublish",
            json!({ "name": "alice-phone", "aliases": [alias], "tipRelay": world.relay, "connection": connection }),
        )
    };
    let phone_takes = || {
        world.reference.ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
    };

    let winner_name = if hushroom_first {
        // Hushroom's rename lands; the phone, which has not read the
        // stream, renames from the same epoch and lands second. The
        // reference knows it lost, and publishes its state all the same.
        alice
            .runtime
            .update_group_metadata(&gid, Some("Hushroom's name"), None)
            .await
            .unwrap();
        phone_renames().await;
        phone_publishes().await;
        // Hushroom keeps its own, says so, and puts it back in the tip.
        alice.runtime.reconcile_tip().await.unwrap();
        assert_eq!(alice.group_name(&gid), "Hushroom's name");
        let kept = alice
            .runtime
            .store_messages(&gid)
            .unwrap()
            .iter()
            .filter(|m| m.content == FORK_KEPT_NOTICE)
            .count();
        assert_eq!(kept, 1);
        let sent = alice.runtime.publish_multi_device().await.unwrap();
        assert_eq!(sent.groups.len(), 1, "{sent:?}");
        let taken = phone_takes().await;
        assert_eq!(
            taken["groups"][0]["outcome"],
            json!("fork-resolved"),
            "{taken}"
        );
        assert_eq!(
            taken["groups"][0]["fingerprint"],
            json!(alice.fingerprint(&gid)),
            "{taken}"
        );
        "Hushroom's name"
    } else {
        // Hushroom has read the stream and made its commit, which waits at
        // the gate; the phone's is taken first.
        gate.hold_after(1);
        let renaming = tokio::spawn({
            let runtime = alice.runtime.clone();
            let gid = gid.clone();
            async move {
                runtime
                    .update_group_metadata(&gid, Some("Hushroom's name"), None)
                    .await
            }
        });
        gate.held().await;
        let theirs = phone_renames().await;
        assert_eq!(theirs["epoch"], json!((before + 1).to_string()));
        gate.let_go();
        // Hushroom's lands second: it is told so, goes back, and waits.
        let lost = renaming.await.unwrap().unwrap_err();
        assert!(
            lost.to_string().contains("another of your devices"),
            "{lost}"
        );
        assert_eq!(alice.epoch(&gid), before.to_string());
        // The phone publishes; Hushroom moves to its state.
        let published = phone_publishes().await;
        let taken = alice.runtime.reconcile_tip().await.unwrap();
        assert_eq!(taken.advanced, vec![gid.clone()], "{taken:?} {published}");
        let phone = phone_takes().await;
        assert_eq!(
            phone["groups"][0]["fingerprint"],
            json!(alice.fingerprint(&gid)),
            "{phone}"
        );
        "The phone's name"
    };

    assert_eq!(alice.epoch(&gid), (before + 1).to_string());
    assert_eq!(alice.group_name(&gid), winner_name);
    assert!(!alice.is_stale(&gid));
    let synced = world.sync("bob").await;
    assert_eq!(synced["group"]["epoch"], json!((before + 1).to_string()));
    assert_eq!(synced["group"]["metadata"]["name"], json!(winner_name));
    // All three still read each other.
    alice.say(&gid, "from hushroom, after the race").await;
    last_is(&world.heard("bob").await, "from hushroom, after the race");
    world
        .reference
        .ask(
            "send",
            json!({ "name": "alice-phone", "alias": alias, "text": "from the phone, after the race" }),
        )
        .await;
    last_is(&world.heard("bob").await, "from the phone, after the race");
    world.say("bob", "from bob, after the race").await;
    last_is(&alice.heard(&gid).await, "from bob, after the race");
}

#[tokio::test]
async fn two_devices_of_one_account_race_and_hushrooms_commit_is_first() {
    two_devices_race(true).await;
}

#[tokio::test]
async fn two_devices_of_one_account_race_and_the_reference_phones_commit_is_first() {
    two_devices_race(false).await;
}

/// Hushroom, no admin of the group, mends its keys after losing messages
/// to a reference phone of the same account twice (Cordn multi-device
/// 10.1): a reference Bob takes the self-update, and the phone moves to it
/// through Hushroom's document.
/// Hushroom makes a new pairing code for a tip the reference client made
/// (Cordn multi-device 11). The reference phone, given the new code, reads
/// the new tip, still without a document key, and moves forward with
/// Hushroom's next commit through it.
#[tokio::test]
async fn a_reference_device_given_hushrooms_new_pairing_code_follows_it() {
    let Some(world) = World::start().await else {
        return;
    };
    let (alice, gid, old, alias) = alice_on_two_devices(&world, Arc::new(world.way_out())).await;
    let code = alice.runtime.rotate_pairing_code().await.unwrap();
    assert!(alice.runtime.md_config().unwrap().owner_sealed);
    // The reference client reads its own form of the code, `naddr::nsec`.
    let payload = hushroom_cordn::md::decode_connection_string(&code).unwrap();
    let connection = format!(
        "{}::{}",
        payload.naddr.encode().unwrap(),
        hushroom_cordn::nostr::NostrKeys::parse_secret(&payload.ephemeral_private_key_hex)
            .unwrap()
            .nsec()
    );
    assert_ne!(connection, old);

    alice
        .runtime
        .update_group_metadata(&gid, Some("Renamed"), None)
        .await
        .unwrap();
    alice.runtime.catch_up_group(&gid).await.unwrap();
    let sent = alice.runtime.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    let taken = world
        .reference
        .ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
        .await;
    assert_eq!(taken["groups"][0]["gid"], json!(gid), "{taken}");
    assert_eq!(
        taken["groups"][0]["outcome"],
        json!("fast-forwarded"),
        "{taken}"
    );
    let synced = world
        .reference
        .ask("sync", json!({ "name": "alice-phone", "alias": alias }))
        .await;
    assert_eq!(synced["group"]["metadata"]["name"], json!("Renamed"));
    assert_eq!(synced["group"]["epoch"], json!(alice.epoch(&gid)));
}

#[tokio::test]
async fn hushroom_mends_its_keys_and_the_reference_clients_follow() {
    let Some(world) = World::start().await else {
        return;
    };
    let gate = Gate::new(world.way_out());
    let (alice, gid, connection, alias) = alice_on_two_devices(&world, gate.clone()).await;
    let bob = {
        let record = alice.runtime.store_group(&gid).unwrap().unwrap();
        hushroom_cordn::mls::codecs::CordnGroup::restore_snapshot(&record.state_bytes)
            .unwrap()
            .members()
            .into_iter()
            .map(|(_, id)| id)
            .find(|id| !id.eq_ignore_ascii_case(&alice.pubkey()))
            .unwrap()
    };
    let phone_takes = || {
        world.reference.ask(
            "mdTake",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
    };

    // Bob is made an admin, and takes it from Alice.
    alice
        .runtime
        .set_member_admin(&gid, &bob, true)
        .await
        .unwrap();
    world.sync("bob").await;
    world
        .reference
        .ask(
            "updateMetadata",
            json!({
                "name": "bob",
                "alias": "g",
                "metadata": { "name": "Shared", "adminPubkeys": [bob] },
            }),
        )
        .await;
    alice.heard(&gid).await;
    let group = alice.runtime.store_group(&gid).unwrap().unwrap();
    assert_eq!(group.metadata.unwrap().admin_pubkeys, vec![bob.clone()]);
    alice.runtime.publish_multi_device().await.unwrap();
    let phone = phone_takes().await;
    assert_eq!(
        phone["groups"][0]["fingerprint"],
        json!(alice.fingerprint(&gid)),
        "{phone}"
    );

    // Hushroom and the phone send at the same moment, with the same key
    // number: each loses the other's. It heals as they read past each
    // other, and comes again. Hushroom mends it.
    let before: u64 = alice.epoch(&gid).parse().unwrap();
    let phone_says = |text: String| {
        world.reference.ask(
            "send",
            json!({ "name": "alice-phone", "alias": alias, "text": text }),
        )
    };
    let bob_reads = || {
        world
            .reference
            .ask("sync", json!({ "name": "bob", "alias": "g" }))
    };
    for run in 1..=2 {
        gate.hold_after(1);
        let sending = tokio::spawn({
            let runtime = alice.runtime.clone();
            let gid = gid.clone();
            async move {
                runtime
                    .send_text(&gid, &format!("hushroom, run {run}"), None)
                    .await
            }
        });
        gate.held().await;
        phone_says(format!("phone, run {run}")).await;
        gate.let_go();
        sending.await.unwrap().unwrap();
        let heard = alice.heard(&gid).await;
        assert!(!heard.contains(&format!("phone, run {run}")), "{heard:?}");
        // They read each other again.
        alice.say(&gid, &format!("hushroom, after run {run}")).await;
        phone_says(format!("phone, after run {run}")).await;
        let heard = alice.heard(&gid).await;
        assert!(
            heard.contains(&format!("phone, after run {run}")),
            "{heard:?}"
        );
        let expected = if run == 1 {
            Repair::NotNeeded("nothing to mend at this epoch")
        } else {
            Repair::Made
        };
        assert_eq!(
            alice.runtime.repair_divergence(&gid).await.unwrap(),
            expected
        );
    }
    assert_eq!(alice.epoch(&gid), (before + 1).to_string());
    let synced = bob_reads().await;
    assert_eq!(synced["group"]["epoch"], json!((before + 1).to_string()));

    // The phone takes the state after it from Hushroom's document.
    alice.runtime.publish_multi_device().await.unwrap();
    let phone = phone_takes().await;
    assert_eq!(
        phone["groups"][0]["fingerprint"],
        json!(alice.fingerprint(&gid)),
        "{phone}"
    );

    // All three read each other.
    alice.say(&gid, "from hushroom, mended").await;
    last_is(&texts_of(&bob_reads().await), "from hushroom, mended");
    world
        .reference
        .ask(
            "send",
            json!({ "name": "alice-phone", "alias": alias, "text": "from the phone, mended" }),
        )
        .await;
    last_is(&texts_of(&bob_reads().await), "from the phone, mended");
    assert!(
        alice
            .heard(&gid)
            .await
            .contains(&"from the phone, mended".to_string())
    );
    world.say("bob", "from bob, mended").await;
    last_is(&alice.heard(&gid).await, "from bob, mended");
}

/// One account on Hushroom and on reference devices shares its last-resort
/// key package through the meta document (Cordn multi-device 11.5): an
/// invitation made with Hushroom's opens on a reference device of the
/// account, and one made with a reference device's opens on Hushroom.
#[tokio::test]
async fn an_invitation_opens_on_whichever_device_of_the_account_holds_its_key_package() {
    let Some(world) = World::start().await else {
        return;
    };
    let gate = Gate::new(world.way_out());
    let (alice, _gid, connection, _alias) = alice_on_two_devices(&world, gate.clone()).await;
    let hushrooms = alice
        .runtime
        .store_key_package_infos()
        .unwrap()
        .into_iter()
        .find(|k| k.is_last_resort)
        .unwrap()
        .kp_ref;

    // Hushroom's package goes out in its meta document, and the phone
    // takes it in. Bob invites Alice; the phone opens it.
    alice.runtime.publish_multi_device().await.unwrap();
    let taken = world
        .reference
        .ask(
            "mdTakeKeyPackage",
            json!({ "name": "alice-phone", "connection": connection, "tipRelay": world.relay }),
        )
        .await;
    assert_eq!(taken["loaded"], json!(true), "{taken}");
    assert_eq!(taken["coordinators"], json!([world.coordinator]), "{taken}");
    let invite = |alias: &'static str| {
        let world = &world;
        let alice_pk = alice.pubkey();
        async move {
            world
                .reference
                .ask(
                    "createGroup",
                    json!({ "name": "bob", "alias": alias, "metadata": { "name": alias } }),
                )
                .await;
            world
                .reference
                .ask(
                    "addMember",
                    json!({ "name": "bob", "alias": alias, "pubkey": alice_pk }),
                )
                .await
        }
    };
    let added = invite("first").await;
    assert_eq!(added["keyPackageReference"], json!(hushrooms), "{added}");
    let joined = world
        .reference
        .ask("join", json!({ "name": "alice-phone", "alias": "first" }))
        .await;
    assert_eq!(joined["metadata"]["name"], json!("first"), "{joined}");

    // Another reference device makes a last-resort package of its own,
    // which the coordinator serves from now on, and publishes it in a meta
    // document. Hushroom takes it in, and opens Bob's next invitation.
    let made = world
        .reference
        .ask(
            "genKeyPackage",
            json!({ "name": "alice-tip", "lastResort": true }),
        )
        .await;
    let theirs = made["keyPackageRef"].as_str().unwrap().to_string();
    world
        .reference
        .ask(
            "mdPublish",
            json!({
                "name": "alice-tip",
                "aliases": [],
                "withMeta": true,
                "tipRelay": world.relay,
                "connection": connection,
            }),
        )
        .await;
    alice.runtime.reconcile_tip().await.unwrap();
    let held: Vec<String> = alice
        .runtime
        .store_key_package_infos()
        .unwrap()
        .into_iter()
        .map(|k| k.kp_ref)
        .collect();
    assert!(held.contains(&theirs), "{held:?}");
    assert!(
        alice
            .runtime
            .reconcile_key_packages(&world.coordinator)
            .await
            .unwrap()
            .is_here()
    );
    let added = invite("second").await;
    assert_eq!(added["keyPackageReference"], json!(theirs), "{added}");
    alice.runtime.poll_inbox().await.unwrap();
    let welcome = alice
        .runtime
        .store_pending_welcomes()
        .unwrap()
        .into_iter()
        .find(|w| w.kp_ref == theirs)
        .expect("the invitation made with the reference device's package");
    let group = alice.runtime.accept_welcome(&welcome).await.unwrap();
    assert_eq!(group.metadata.unwrap().name, "second");
}
