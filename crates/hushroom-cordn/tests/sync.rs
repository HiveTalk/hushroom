//! Following a group's stream: nothing another member posted is lost, and
//! what cannot be read is said, not skipped in silence.

use std::sync::Arc;

use hushroom_cordn::chat::kinds::KIND_SYSTEM;
use hushroom_cordn::codec::sealed::SealedPayload;
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay, PostFault};
use hushroom_cordn::contextvm::client::{ContextVmClient, ContextVmConfig};
use hushroom_cordn::contextvm::coordinator::CordnCoordinatorApi;
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::runtime::{
    AccountRuntime, CHANGE_NOTICE_EVENT_PREFIX, LOST_CHANGE_NOTICE, SIBLING_SEND_NOTICE,
    TransportOverride, UNDONE_CHANGE_NOTICE, UNREADABLE_NOTICE,
};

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
        self.post(&sealed).await;
    }

    /// Posts a payload to the group's stream as someone outside it.
    async fn post(&self, msg_64: &str) {
        let client = || {
            ContextVmClient::new(
                self.coordinator.keys.public_key_hex(),
                Arc::new(NostrKeys::generate()),
                self.relay.clone(),
                ContextVmConfig::default(),
            )
        };
        CordnCoordinatorApi::new(client(), client())
            .msg_post(&self.gid, msg_64)
            .await
            .unwrap();
    }
}

async fn pair() -> Pair {
    pair_where(false).await
}

/// The pair, with Bob an admin of the group as well when asked.
async fn pair_where(bob_is_admin: bool) -> Pair {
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
        runtime
            .reconcile_key_packages(&coordinator_pk)
            .await
            .unwrap();
    }
    let admins = if bob_is_admin {
        vec![bob.pubkey_hex().to_string()]
    } else {
        vec![]
    };
    let created = alice
        .create_group(Some(&coordinator_pk), "Sync", "", admins, None)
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
    let Pair {
        alice, bob, gid, ..
    } = &pair().await;
    // Bob's message is on the coordinator before Alice looks, and Alice
    // posts without having fetched it.
    bob.send_text(gid, "from bob, first", None).await.unwrap();
    alice
        .send_text(gid, "from alice, second", None)
        .await
        .unwrap();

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
    assert_eq!(
        texts(bob, gid),
        vec!["from bob, first", "from alice, second"]
    );
}

#[tokio::test]
async fn changing_the_group_does_not_skip_what_others_posted_first() {
    let Pair {
        alice, bob, gid, ..
    } = &pair().await;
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
    alice
        .send_text(gid, "after the rename", None)
        .await
        .unwrap();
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
    let Pair {
        alice, bob, gid, ..
    } = &pair;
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
async fn clearing_the_notices_takes_them_out_of_this_device_alone() {
    let pair = pair().await;
    let Pair {
        alice, bob, gid, ..
    } = &pair;
    bob.send_text(gid, "before", None).await.unwrap();
    pair.post_unopenable(b"one").await;
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(notices(alice, gid), 1);
    assert_eq!(branch(alice, gid).as_deref(), Some("stale"));
    let read_to = alice.store_group(gid).unwrap().unwrap().fetch_cursor;

    // The line and the mark go, what was read stays, and the stream is not
    // read again from before them.
    assert_eq!(alice.clear_unreadable_notices(gid).await.unwrap(), 1);
    assert_eq!(notices(alice, gid), 0);
    assert_eq!(branch(alice, gid), None);
    assert_eq!(texts(alice, gid), vec!["before"]);
    let after = alice.store_group(gid).unwrap().unwrap();
    assert_eq!(after.behind_cursor, None);
    assert_eq!(after.fetch_cursor, read_to);
    assert_eq!(alice.clear_unreadable_notices(gid).await.unwrap(), 0);
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(
        notices(alice, gid),
        0,
        "what was cleared does not come back"
    );

    // The next one this device cannot open is said again, and the group
    // goes on as before.
    pair.post_unopenable(b"two").await;
    bob.send_text(gid, "after", None).await.unwrap();
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(notices(alice, gid), 1);
    assert_eq!(texts(alice, gid), vec!["before", "after"]);
}

#[tokio::test]
async fn a_message_sent_without_the_seal_is_not_read() {
    use base64::Engine as _;
    use hushroom_cordn::chat::kinds::KIND_TEXT;
    use hushroom_cordn::codec::Envelope;
    use hushroom_cordn::mls::codecs::CordnGroup;

    let pair = pair().await;
    let Pair {
        alice, bob, gid, ..
    } = &pair;

    // A message Bob's own state made, good in every way but the seal.
    let state = bob.store_group(gid).unwrap().unwrap().state_bytes;
    let mut bobs = CordnGroup::restore_snapshot(&state).unwrap();
    let envelope = Envelope::build(
        bob.pubkey_hex(),
        KIND_TEXT as u16,
        vec![],
        "bare",
        1_700_000_000,
    );
    let message = bobs
        .encrypt_application(&envelope.encode(), bob.pubkey_hex().as_bytes())
        .unwrap();

    // Posted as it is, the stream is read past it and it is said once.
    pair.post(&base64::engine::general_purpose::STANDARD.encode(&message))
        .await;
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(alice, gid), Vec::<String>::new());
    assert_eq!(notices(alice, gid), 1);

    // The same message under the group's seal is read.
    let key = bobs.exporter_group_payload().unwrap();
    pair.post(&SealedPayload::seal(&key, &message).unwrap())
        .await;
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(alice, gid), vec!["bare"]);
}

#[tokio::test]
async fn a_long_backlog_comes_in_pages_and_keeps_what_arrived() {
    use std::sync::atomic::Ordering;
    let pair = pair().await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;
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
    assert!(
        fetches.iter().all(|call| call["limit"] == 500),
        "every read is bounded"
    );
}

fn name(runtime: &AccountRuntime, gid: &str) -> String {
    let group = runtime.store_group(gid).unwrap().unwrap();
    group.metadata.map(|m| m.name).unwrap_or_default()
}

fn epoch(runtime: &AccountRuntime, gid: &str) -> u64 {
    runtime.store_group(gid).unwrap().unwrap().epoch
}

fn change_notices(runtime: &AccountRuntime, gid: &str) -> Vec<String> {
    runtime
        .store_messages(gid)
        .unwrap()
        .into_iter()
        .filter(|m| m.event_id.starts_with(CHANGE_NOTICE_EVENT_PREFIX))
        .map(|m| m.content)
        .collect()
}

/// Each says something and the other reads it: they are in the same epoch.
async fn assert_they_still_talk(pair: &Pair, tag: &str) {
    let Pair {
        alice, bob, gid, ..
    } = pair;
    alice
        .send_text(gid, &format!("alice {tag}"), None)
        .await
        .unwrap();
    bob.catch_up_group(gid).await.unwrap();
    bob.send_text(gid, &format!("bob {tag}"), None)
        .await
        .unwrap();
    alice.catch_up_group(gid).await.unwrap();
    for runtime in [alice, bob] {
        let said = texts(runtime, gid);
        assert!(said.contains(&format!("alice {tag}")), "{said:?}");
        assert!(said.contains(&format!("bob {tag}")), "{said:?}");
        assert_eq!(notices(runtime, gid), 0, "nothing went unread");
    }
}

#[tokio::test]
async fn a_change_the_coordinator_refused_is_undone() {
    let pair = pair().await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;
    let before = epoch(alice, gid);

    *coordinator.post_fault.lock().await = PostFault::Refused;
    let refused = alice
        .update_group_metadata(gid, Some("Renamed"), None)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("The change was not made"),
        "{refused}"
    );
    // Alice is where she was, not alone in an epoch nobody else reached.
    assert_eq!(name(alice, gid), "Sync");
    assert_eq!(epoch(alice, gid), before);
    // She was told by the error; the group needs no line about it.
    assert!(change_notices(alice, gid).is_empty());

    *coordinator.post_fault.lock().await = PostFault::None;
    assert_they_still_talk(&pair, "after the refusal").await;

    // And the change can be made again.
    alice
        .update_group_metadata(gid, Some("Renamed"), None)
        .await
        .unwrap();
    bob.catch_up_group(gid).await.unwrap();
    assert_eq!(name(bob, gid), "Renamed");
    assert_they_still_talk(&pair, "after the rename").await;
}

#[tokio::test]
async fn a_change_whose_answer_was_lost_is_found_in_the_stream() {
    let pair = pair().await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;

    // The coordinator keeps the commit and the answer never arrives. The
    // commit is not sent again: the stream shows it landed.
    let posts_before = coordinator.calls_to("msg_post").await.len();
    *coordinator.post_fault.lock().await = PostFault::AnswerLost;
    alice
        .update_group_metadata(gid, Some("Renamed"), None)
        .await
        .unwrap();
    *coordinator.post_fault.lock().await = PostFault::None;
    assert_eq!(
        coordinator.calls_to("msg_post").await.len(),
        posts_before + 1
    );
    assert_eq!(name(alice, gid), "Renamed");

    bob.catch_up_group(gid).await.unwrap();
    assert_eq!(name(bob, gid), "Renamed");
    assert_they_still_talk(&pair, "after the rename").await;
}

#[tokio::test]
async fn the_change_that_came_second_gives_way_to_the_first() {
    let pair = pair_where(true).await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;
    let before = epoch(alice, gid);

    // Bob's rename is on its way and Bob is told it failed.
    *coordinator.post_fault.lock().await = PostFault::Held;
    bob.update_group_metadata(gid, Some("Bob's name"), None)
        .await
        .unwrap_err();
    assert_eq!(name(bob, gid), "Sync");
    *coordinator.post_fault.lock().await = PostFault::None;

    // Alice renames from the same epoch, and Bob's commit reaches the
    // stream just ahead of hers. Everyone follows Bob's.
    let lost = alice
        .update_group_metadata(gid, Some("Alice's name"), None)
        .await
        .unwrap_err();
    assert!(
        lost.to_string()
            .contains("Someone else changed the group first"),
        "{lost}"
    );
    assert_eq!(name(alice, gid), "Bob's name");
    assert_eq!(epoch(alice, gid), before + 1);

    // Bob had gone back; his commit is there after all, and he takes it.
    bob.catch_up_group(gid).await.unwrap();
    assert_eq!(name(bob, gid), "Bob's name");
    assert_eq!(epoch(bob, gid), before + 1);
    assert_they_still_talk(&pair, "after the race").await;
}

#[tokio::test]
async fn a_change_left_unconfirmed_is_settled_by_the_next_read() {
    use std::sync::atomic::Ordering::Relaxed;
    let pair = pair_where(true).await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;

    // Alice's rename is refused and the stream cannot be read either, as
    // when the connection drops mid-change: nothing is known.
    *coordinator.post_fault.lock().await = PostFault::Refused;
    coordinator.blind_after_post.store(true, Relaxed);
    let unknown = alice
        .update_group_metadata(gid, Some("Renamed"), None)
        .await
        .unwrap_err();
    assert!(
        unknown.to_string().contains("could not be confirmed"),
        "{unknown}"
    );
    // Until it is known, nothing more is sealed under the new epoch.
    let held = alice.send_text(gid, "too soon", None).await.unwrap_err();
    assert!(held.to_string().contains("still being confirmed"), "{held}");

    // The connection returns. A whole read does not hold the commit, so
    // it is undone, and the group says so.
    let mend = async || {
        *coordinator.post_fault.lock().await = PostFault::None;
        coordinator.blind_after_post.store(false, Relaxed);
        coordinator.refuse_reads.store(false, Relaxed);
    };
    mend().await;
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(name(alice, gid), "Sync");
    assert_eq!(change_notices(alice, gid), vec![UNDONE_CHANGE_NOTICE]);
    assert_they_still_talk(&pair, "after the undo").await;

    // The other way round: a commit unconfirmed when another member's
    // lands first, learned with nobody waiting for it.
    *coordinator.post_fault.lock().await = PostFault::Held;
    bob.update_group_metadata(gid, Some("Bob's name"), None)
        .await
        .unwrap_err();
    *coordinator.post_fault.lock().await = PostFault::AnswerLost;
    coordinator.blind_after_post.store(true, Relaxed);
    alice
        .update_group_metadata(gid, Some("Alice's name"), None)
        .await
        .unwrap_err();
    mend().await;
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    alice.catch_up_coordinator(&coordinator_pk).await.unwrap();
    assert_eq!(name(alice, gid), "Bob's name");
    assert_eq!(
        change_notices(alice, gid),
        vec![UNDONE_CHANGE_NOTICE, LOST_CHANGE_NOTICE]
    );
    bob.catch_up_group(gid).await.unwrap();
    assert_they_still_talk(&pair, "after the second race").await;
}

/// A third account on the pair's coordinator, with a key package published.
async fn newcomer(pair: &Pair, name: &str) -> (Arc<AccountRuntime>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let runtime = AccountRuntime::create_identity(
        dir.path(),
        Some(name),
        TransportOverride::Fixed(pair.relay.clone()),
    )
    .unwrap();
    let coordinator_pk = pair.coordinator.keys.public_key_hex().to_string();
    runtime
        .add_coordinator(&coordinator_pk, Some("Fake"), vec![], true)
        .unwrap();
    runtime
        .reconcile_key_packages(&coordinator_pk)
        .await
        .unwrap();
    (runtime, dir)
}

#[tokio::test]
async fn an_invitation_goes_out_only_for_a_commit_that_landed() {
    let pair = pair().await;
    let Pair {
        alice,
        gid,
        coordinator,
        ..
    } = &pair;
    let (carol, _dir) = newcomer(&pair, "Carol").await;
    let members =
        |runtime: &AccountRuntime| runtime.store_group(gid).unwrap().unwrap().member_count;
    assert_eq!(members(alice), 2);

    // The commit adding Carol is refused: she is not a member, and no
    // welcome waits for her into a group that does not have her.
    *coordinator.post_fault.lock().await = PostFault::Refused;
    alice
        .invite_members(gid, &[carol.pubkey_hex().to_string()])
        .await
        .unwrap_err();
    *coordinator.post_fault.lock().await = PostFault::None;
    assert_eq!(members(alice), 2);
    carol.poll_inbox().await.unwrap();
    assert!(carol.store_pending_welcomes().unwrap().is_empty());
    assert!(
        coordinator.calls_to("welcome_store").await.len() == 1,
        "only Bob's, from the start"
    );

    // The refused commit took Carol's key package. It is her last-resort
    // one, which a coordinator goes on serving; her client checks that it
    // is, as it does at every start.
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    carol.reconcile_key_packages(&coordinator_pk).await.unwrap();

    // Invited again with the answer lost: the commit is found in the
    // stream, and the welcome follows it there.
    *coordinator.post_fault.lock().await = PostFault::AnswerLost;
    let added = alice
        .invite_members(gid, &[carol.pubkey_hex().to_string()])
        .await
        .unwrap();
    *coordinator.post_fault.lock().await = PostFault::None;
    assert_eq!(added, vec![carol.pubkey_hex().to_string()]);
    assert_eq!(members(alice), 3);
    carol.poll_inbox().await.unwrap();
    let welcomes = carol.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1);
    carol.accept_welcome(&welcomes[0]).await.unwrap();

    alice.send_text(gid, "welcome, carol", None).await.unwrap();
    carol.catch_up_group(gid).await.unwrap();
    assert_eq!(texts(&carol, gid), vec!["welcome, carol"]);
    assert_they_still_talk(&pair, "with carol in").await;
}

/// A copy of Alice's account made from a backup of it: the same member of
/// the group, kept in another folder.
async fn copy_of_alice(pair: &Pair) -> (Arc<AccountRuntime>, tempfile::TempDir) {
    let backup = pair
        .alice
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = AccountRuntime::restore_backup(
        dir.path(),
        &backup,
        Some("pw"),
        None,
        TransportOverride::Fixed(pair.relay.clone()),
    )
    .unwrap();
    (copy, dir)
}

/// Leaves a change of Alice's unconfirmed: the post is refused and the
/// stream cannot be read, so her device runs on the state after the change
/// and keeps the state before it to go back to.
async fn alice_changes_and_cannot_learn_what_became_of_it(pair: &Pair, name: &str) {
    use std::sync::atomic::Ordering::Relaxed;
    *pair.coordinator.post_fault.lock().await = PostFault::Refused;
    pair.coordinator.blind_after_post.store(true, Relaxed);
    pair.alice
        .update_group_metadata(&pair.gid, Some(name), None)
        .await
        .unwrap_err();
    *pair.coordinator.post_fault.lock().await = PostFault::None;
    pair.coordinator.blind_after_post.store(false, Relaxed);
    pair.coordinator.refuse_reads.store(false, Relaxed);
}

#[tokio::test]
async fn a_backup_that_is_further_on_is_not_undone_by_an_unconfirmed_change() {
    let pair = pair_where(true).await;
    let Pair {
        alice, bob, gid, ..
    } = &pair;
    let (copy, _copy_dir) = copy_of_alice(&pair).await;

    // Alice's device makes a change that nobody confirmed. Then the group
    // moves on twice without it, and only the copy follows.
    alice_changes_and_cannot_learn_what_became_of_it(&pair, "Alice's").await;
    bob.update_group_metadata(gid, Some("Once"), None)
        .await
        .unwrap();
    bob.update_group_metadata(gid, Some("Twice"), None)
        .await
        .unwrap();
    copy.catch_up_group(gid).await.unwrap();
    let further = copy
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let reached = epoch(&copy, gid);

    // The device takes the copy's backup, which is further on.
    assert!(epoch(alice, gid) < reached);
    alice.merge_backup_json(&further, Some("pw")).await.unwrap();
    assert_eq!(epoch(alice, gid), reached);

    // The next read finds no such change in the stream. What it must not
    // do is go back to the state kept from before that change: the group
    // stands on the backup's now.
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(epoch(alice, gid), reached);
    assert_eq!(name(alice, gid), "Twice");
    assert_they_still_talk(&pair, "after the merge").await;
}

#[tokio::test]
async fn a_backup_does_not_stand_in_for_a_change_this_device_has_yet_to_read() {
    let pair = pair_where(true).await;
    let Pair {
        alice, bob, gid, ..
    } = &pair;
    let (copy, _copy_dir) = copy_of_alice(&pair).await;

    // Alice's device makes a change that nobody confirmed. Bob's change
    // from the same epoch lands, and only the copy has read it.
    alice_changes_and_cannot_learn_what_became_of_it(&pair, "Alice's name").await;
    bob.update_group_metadata(gid, Some("Bob's name"), None)
        .await
        .unwrap();
    copy.catch_up_group(gid).await.unwrap();
    let read_it = copy
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let reached = epoch(&copy, gid);

    // The device counts the same epoch as the backup, by its own change,
    // and keeps its own state. The backup's line about Bob's change is not
    // this device having read that change.
    assert_eq!(epoch(alice, gid), reached);
    alice.merge_backup_json(&read_it, Some("pw")).await.unwrap();

    // Reading the stream, it finds Bob's change came first, gives its own
    // up and follows the group.
    alice.catch_up_group(gid).await.unwrap();
    assert_eq!(name(alice, gid), "Bob's name");
    assert_eq!(epoch(alice, gid), reached);
    assert_eq!(change_notices(alice, gid), vec![LOST_CHANGE_NOTICE]);
    assert_they_still_talk(&pair, "after the merge").await;
}

#[tokio::test]
async fn an_invitation_still_owed_is_sent_after_a_backup_is_merged() {
    use std::sync::atomic::Ordering::Relaxed;
    let pair = pair_where(true).await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;
    let (carol, _carol_dir) = newcomer(&pair, "Carol").await;

    // Alice adds Carol. The commit lands and the welcome does not go out:
    // the device keeps a record that it owes one.
    coordinator.refuse_welcomes.store(true, Relaxed);
    let owed = alice
        .invite_members(gid, &[carol.pubkey_hex().to_string()])
        .await
        .unwrap_err();
    assert!(owed.to_string().contains("will be sent again"), "{owed}");
    carol.poll_inbox().await.unwrap();
    assert!(carol.store_pending_welcomes().unwrap().is_empty());

    // A copy of the account, made now, follows the group one change on,
    // and its backup is merged into the device that owes the welcome.
    let (copy, _copy_dir) = copy_of_alice(&pair).await;
    bob.update_group_metadata(gid, Some("Later"), None)
        .await
        .unwrap();
    copy.catch_up_group(gid).await.unwrap();
    let further = copy
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    assert!(epoch(alice, gid) < epoch(&copy, gid));
    alice.merge_backup_json(&further, Some("pw")).await.unwrap();
    assert_eq!(epoch(alice, gid), epoch(&copy, gid));

    // The connection is back. The next read sends what is owed, and Carol
    // can join.
    coordinator.refuse_welcomes.store(false, Relaxed);
    alice.catch_up_group(gid).await.unwrap();
    carol.poll_inbox().await.unwrap();
    let welcomes = carol.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1, "the welcome went out after the merge");
    carol.accept_welcome(&welcomes[0]).await.unwrap();
    carol.catch_up_group(gid).await.unwrap();
    assert_eq!(name(&carol, gid), "Later");
    assert_they_still_talk(&pair, "with carol invited").await;
}

/// What one device of Alice's shows of the group: its texts, the lines
/// saying something could not be read, and whether it is marked behind.
fn view(runtime: &AccountRuntime, gid: &str) -> (Vec<String>, usize, Option<String>) {
    let record = runtime.store_group(gid).unwrap().unwrap();
    (texts(runtime, gid), notices(runtime, gid), record.branch)
}

/// Two devices of one account share its place in the group, so a message
/// each sends before seeing the other's uses the same key number (Cordn
/// multi-device 10.1). That is the other device talking, not damage: the
/// group is not marked stale for it, the timeline says once for a run of
/// them that a message could not be read, and everything after is read.
#[tokio::test]
async fn a_send_from_this_accounts_other_device_does_not_mark_the_group_stale() {
    use std::sync::atomic::Ordering::Relaxed;
    let pair = pair().await;
    let Pair {
        alice,
        bob,
        gid,
        coordinator,
        ..
    } = &pair;
    alice.send_text(gid, "alice, first", None).await.unwrap();
    alice.catch_up_group(gid).await.unwrap();
    let (laptop, _laptop_dir) = copy_of_alice(&pair).await;

    // The desktop sends two; the laptop sends two without reading the
    // stream first, so it uses the same two key numbers.
    for text in ["desktop one", "desktop two"] {
        alice.send_text(gid, text, None).await.unwrap();
    }
    coordinator.refuse_reads.store(true, Relaxed);
    for text in ["laptop one", "laptop two"] {
        laptop.send_text(gid, text, None).await.unwrap();
    }
    coordinator.refuse_reads.store(false, Relaxed);

    let sibling_lines = |device: &AccountRuntime| {
        device
            .store_messages(gid)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_SYSTEM && m.content == SIBLING_SEND_NOTICE)
            .count()
    };
    for (device, own) in [(alice, "desktop"), (&laptop, "laptop")] {
        device.catch_up_group(gid).await.unwrap();
        let (said, unreadable, branch) = view(device, gid);
        assert_eq!(branch, None, "the {own} is not marked behind");
        assert_eq!(
            device.store_group(gid).unwrap().unwrap().behind_cursor,
            None
        );
        assert_eq!(
            unreadable, 0,
            "no line on the {own} says the group lost one"
        );
        assert_eq!(
            sibling_lines(device),
            1,
            "the {own} says once what it missed"
        );
        assert!(said.contains(&format!("{own} two")), "{said:?}");
    }

    // The group goes on for both devices.
    bob.send_text(gid, "bob, after", None).await.unwrap();
    for device in [alice, &laptop] {
        device.catch_up_group(gid).await.unwrap();
        let (said, unreadable, branch) = view(device, gid);
        assert!(said.contains(&"bob, after".to_string()), "{said:?}");
        assert_eq!((unreadable, branch), (0, None));
        assert_eq!(sibling_lines(device), 1);
    }
}
