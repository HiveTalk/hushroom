//! Following a group's stream: nothing another member posted is lost, and
//! what cannot be read is said, not skipped in silence.

use std::sync::Arc;

use hushroom_cordn::chat::kinds::KIND_SYSTEM;
use hushroom_cordn::codec::sealed::SealedPayload;
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::contextvm::client::{ContextVmClient, ContextVmConfig};
use hushroom_cordn::contextvm::coordinator::CordnCoordinatorApi;
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride, UNREADABLE_NOTICE};

/// Two accounts on one fake coordinator, in one group Alice made.
struct Pair {
    alice: Arc<AccountRuntime>,
    bob: Arc<AccountRuntime>,
    gid: String,
    relay: Arc<InMemoryRelay>,
    coordinator: Arc<FakeCordnServer>,
    _dirs: Vec<tempfile::TempDir>,
}

impl Pair {
    /// Posts a payload sealed under a key the group does not have, as a
    /// message of an epoch this device never reached would be. Anyone who
    /// knows the group's id can post: the coordinator does not check.
    async fn post_unopenable(&self, bytes: &[u8]) {
        let sealed = SealedPayload::seal(&[9u8; 32], bytes).unwrap();
        let client = || {
            ContextVmClient::new(
                self.coordinator.keys.public_key_hex(),
                Arc::new(NostrKeys::generate()),
                self.relay.clone(),
                ContextVmConfig::default(),
            )
        };
        CordnCoordinatorApi::new(client(), client())
            .msg_post(&self.gid, &sealed)
            .await
            .unwrap();
    }
}

async fn pair() -> Pair {
    let relay = Arc::new(InMemoryRelay::new());
    let coordinator = FakeCordnServer::start(relay.clone());
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    let dirs = vec![tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let account = |dir: &tempfile::TempDir, name: &str| {
        AccountRuntime::create_identity(
            dir.path(),
            Some(name),
            TransportOverride::Fixed(relay.clone()),
        )
        .unwrap()
    };
    let alice = account(&dirs[0], "Alice");
    let bob = account(&dirs[1], "Bob");
    for runtime in [&alice, &bob] {
        runtime
            .add_coordinator(&coordinator_pk, Some("Fake"), vec![], true)
            .unwrap();
        runtime.reconcile_key_packages(&coordinator_pk).await.unwrap();
    }
    let created = alice
        .create_group(Some(&coordinator_pk), "Sync", "", vec![], None)
        .await
        .unwrap();
    alice
        .invite_members(&created.gid, &[bob.pubkey_hex()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();
    Pair {
        alice,
        bob,
        gid: created.gid,
        relay,
        coordinator,
        _dirs: dirs,
    }
}

fn texts(runtime: &AccountRuntime, gid: &str) -> Vec<String> {
    runtime
        .store_messages(gid)
        .unwrap()
        .into_iter()
        .filter(|m| m.kind == hushroom_cordn::chat::kinds::KIND_TEXT)
        .map(|m| m.content)
        .collect()
}

#[tokio::test]
async fn posting_does_not_skip_what_others_posted_first() {
    let Pair { alice, bob, gid, .. } = &pair().await;
    // Bob's message is on the coordinator before Alice looks, and Alice
    // posts without having fetched it.
    bob.send_text(gid, "from bob, first", None).await.unwrap();
    alice.send_text(gid, "from alice, second", None).await.unwrap();

    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(
        texts(alice, gid),
        vec!["from bob, first", "from alice, second"],
        "Alice's own post moved her past Bob's message"
    );
    // Her own message came back once and is not shown twice.
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(alice, gid).len(), 2);

    bob.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(bob, gid), vec!["from bob, first", "from alice, second"]);
}

#[tokio::test]
async fn changing_the_group_does_not_skip_what_others_posted_first() {
    let Pair { alice, bob, gid, .. } = &pair().await;
    bob.send_text(gid, "from bob, before the rename", None)
        .await
        .unwrap();
    // Alice renames the group without having fetched Bob's message.
    alice
        .update_group_metadata(gid, Some("Renamed"), None)
        .await
        .unwrap();

    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(alice, gid), vec!["from bob, before the rename"]);

    // Both ends are on the renamed group and still talk.
    bob.catch_up_group(gid).await.unwrap();
    let name = |runtime: &AccountRuntime| {
        runtime
            .store_group(gid)
            .unwrap()
            .unwrap()
            .metadata
            .map(|m| m.name)
    };
    assert_eq!(name(alice).as_deref(), Some("Renamed"));
    assert_eq!(name(bob).as_deref(), Some("Renamed"));
    alice.send_text(gid, "after the rename", None).await.unwrap();
    bob.catch_up_group(gid).await.unwrap();
    assert_eq!(
        texts(bob, gid),
        vec!["from bob, before the rename", "after the rename"]
    );
}

fn notices(runtime: &AccountRuntime, gid: &str) -> usize {
    runtime
        .store_messages(gid)
        .unwrap()
        .into_iter()
        .filter(|m| m.kind == KIND_SYSTEM && m.content == UNREADABLE_NOTICE)
        .count()
}

fn branch(runtime: &AccountRuntime, gid: &str) -> Option<String> {
    runtime.store_group(gid).unwrap().unwrap().branch
}

#[tokio::test]
async fn what_cannot_be_read_is_said_once_and_reading_goes_on() {
    let pair = pair().await;
    let Pair { alice, bob, gid, .. } = &pair;
    bob.send_text(gid, "before", None).await.unwrap();
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(notices(alice, gid), 0);
    assert_eq!(branch(alice, gid), None);

    // Three payloads in a row that no key of the group opens.
    for payload in [&b"one"[..], b"two", b"three"] {
        pair.post_unopenable(payload).await;
    }
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(notices(alice, gid), 1, "one line for the run, not one each");
    assert_eq!(branch(alice, gid).as_deref(), Some("stale"));

    // The stream is read past them, and a message that opens clears the mark.
    bob.send_text(gid, "after", None).await.unwrap();
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(alice, gid), vec!["before", "after"]);
    assert_eq!(branch(alice, gid), None);

    // A later one is said again, and fetching twice does not repeat it.
    pair.post_unopenable(b"another").await;
    alice.catch_up_group(gid).await.unwrap();
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(notices(alice, gid), 2);
}

#[tokio::test]
async fn a_long_backlog_comes_in_pages_and_keeps_what_arrived() {
    use std::sync::atomic::Ordering;
    let pair = pair().await;
    let Pair { alice, bob, gid, coordinator, .. } = &pair;
    let sent: Vec<String> = (1..=5).map(|n| format!("message {n}")).collect();
    for text in &sent {
        alice.send_text(gid, text, None).await.unwrap();
    }
    coordinator.page_cap.store(2, Ordering::Relaxed);

    // The coordinator breaks after its first page. The page that arrived
    // is kept, and the read is given up, not repeated without end.
    coordinator.repeat_pages.store(true, Ordering::Relaxed);
    bob.catch_up_group(gid).await.unwrap_err();
    assert_eq!(texts(bob, gid), sent[..2]);

    // Mended, the next read goes on from there to the end.
    coordinator.repeat_pages.store(false, Ordering::Relaxed);
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    bob.catch_up_coordinator(&coordinator_pk).await.unwrap();
    assert_eq!(texts(bob, gid), sent);
    let fetches = coordinator.calls_to("msg_fetch_many").await;
    assert!(fetches.iter().all(|call| call["limit"] == 500), "every read is bounded");
}
