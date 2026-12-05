//! Following a group's stream: nothing another member posted is lost, and
//! what cannot be read is said, not skipped in silence.

use std::sync::Arc;

use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride};

/// Two accounts on one fake coordinator, in one group Alice made.
struct Pair {
    alice: Arc<AccountRuntime>,
    bob: Arc<AccountRuntime>,
    gid: String,
    _coordinator: Arc<FakeCordnServer>,
    _dirs: Vec<tempfile::TempDir>,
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
        _coordinator: coordinator,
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
