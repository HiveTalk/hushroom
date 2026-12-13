//! One account on two devices (Cordn multi-device): what one device
//! publishes of its groups, the other takes in. The desktop's documents and
//! tip are written here as the spec has them; the laptop pairs with the
//! desktop's code and reads them, over a real WebSocket relay and Blossom
//! server, with the groups' streams on a fake coordinator.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use hushroom_cordn::blossom::BlossomClient;
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::md::{
    DekSeal, Document, GroupDocument, MetaDocument, Naddr, TIP_OUTER_KIND, Tip, TipContents,
    TipGroupEntry, Tombstone, document_address, encode_connection_string,
};
use hushroom_cordn::mls::codecs::CordnGroup;
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::nostr::relay::RelayPool;
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride, UNREADABLE_EVENT_PREFIX};

#[path = "support/blossom.rs"]
mod blossom;
#[path = "support/nostr_relay.rs"]
mod nostr_relay;

/// Alice on a desktop in a group with Bob, and what her other devices
/// meet on: a relay for the tip and a Blossom server for the documents.
struct Fleet {
    owner: NostrKeys,
    desktop: Arc<AccountRuntime>,
    bob: Arc<AccountRuntime>,
    gid: String,
    coordinator_pk: String,
    relay: Arc<InMemoryRelay>,
    _coordinator: Arc<FakeCordnServer>,
    tip_relay: String,
    media: String,
    eph: NostrKeys,
    d_tag: String,
    dek: DekSeal,
    clock: AtomicI64,
    dirs: Vec<tempfile::TempDir>,
}

async fn fleet() -> Fleet {
    let relay = Arc::new(InMemoryRelay::new());
    let coordinator = FakeCordnServer::start(relay.clone());
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    let owner = NostrKeys::generate();
    let dirs = vec![tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let desktop = AccountRuntime::login_secret(
        dirs[0].path(),
        &owner.secret_hex(),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let bob = AccountRuntime::create_identity(
        dirs[1].path(),
        Some("Bob"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    for runtime in [&desktop, &bob] {
        runtime
            .add_coordinator(&coordinator_pk, Some("Fake"), vec![], true)
            .unwrap();
        runtime
            .reconcile_key_packages(&coordinator_pk)
            .await
            .unwrap();
    }
    let created = desktop
        .create_group(Some(&coordinator_pk), "Shared", "", vec![], None)
        .await
        .unwrap();
    desktop
        .invite_members(&created.gid, &[bob.pubkey_hex()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();
    Fleet {
        owner,
        desktop,
        bob,
        gid: created.gid,
        coordinator_pk,
        relay,
        _coordinator: coordinator,
        tip_relay: nostr_relay::start().await,
        media: blossom::start().await,
        eph: NostrKeys::generate(),
        d_tag: "test-tip".into(),
        dek: DekSeal::generate(),
        clock: AtomicI64::new(1_700_000_000),
        dirs,
    }
}

impl Fleet {
    /// The desktop's group as a group document, at the cursor it has read to.
    fn group_document(&self, device: &AccountRuntime, gid: &str) -> GroupDocument {
        let record = device.store_group(gid).unwrap().unwrap();
        let state = CordnGroup::restore_snapshot(&record.state_bytes)
            .unwrap()
            .ts_mls_client_state()
            .unwrap();
        GroupDocument::new(
            gid,
            &record.coordinator_pubkey,
            Vec::new(),
            &state,
            record.fetch_cursor,
            None,
            0,
        )
    }

    /// Seals a document to the DEK and puts it on the Blossom server;
    /// gives its address.
    async fn upload(&self, doc: &Document) -> String {
        let sealed = self.sealed(doc);
        BlossomClient::new()
            .unwrap()
            .upload(&self.media, sealed.as_bytes(), None)
            .await
            .unwrap();
        document_address(&sealed)
    }

    fn sealed(&self, doc: &Document) -> String {
        self.dek.seal(&doc.to_json()).unwrap()
    }

    /// Publishes a tip listing these group documents and meta document.
    async fn publish_tip(&self, groups: &[(&str, &str)], meta: Option<&str>) {
        let contents = TipContents {
            groups: groups
                .iter()
                .map(|(gid, address)| TipGroupEntry {
                    gid: gid.to_string(),
                    address: address.to_string(),
                })
                .collect(),
            meta: meta.map(str::to_string),
            dek_private_key_hex: Some(self.dek.dek_private_key_hex()),
            servers: vec![self.media.clone()],
        };
        let at = self.clock.fetch_add(1, Ordering::SeqCst);
        let tip = Tip::build(&self.owner, &self.eph, &self.d_tag, &contents, at).unwrap();
        RelayPool::new(None)
            .publish(
                std::slice::from_ref(&self.tip_relay),
                tip,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
    }

    /// The desktop publishes its group as it stands now.
    async fn desktop_publishes(&self) -> String {
        let doc = Document::Group(self.group_document(&self.desktop, &self.gid));
        let address = self.upload(&doc).await;
        self.publish_tip(&[(&self.gid, &address)], None).await;
        address
    }

    fn pairing_code(&self) -> String {
        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: self.eph.public_key_hex().to_string(),
            identifier: self.d_tag.clone(),
            relays: vec![self.tip_relay.clone()],
        };
        encode_connection_string(&naddr, &self.eph.secret_hex()).unwrap()
    }

    /// A new device of Alice's, signed in with her key and holding nothing.
    async fn laptop(&mut self) -> Arc<AccountRuntime> {
        let dir = tempfile::tempdir().unwrap();
        let laptop = AccountRuntime::login_secret(
            dir.path(),
            &self.owner.secret_hex(),
            TransportOverride::Fixed(self.relay.clone()),
        )
        .unwrap();
        self.dirs.push(dir);
        laptop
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

fn name(runtime: &AccountRuntime, gid: &str) -> Option<String> {
    runtime
        .store_group(gid)
        .unwrap()
        .and_then(|g| g.metadata)
        .map(|m| m.name)
}

#[tokio::test]
async fn a_paired_device_gets_the_group_and_reads_and_sends_in_it() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    fleet
        .desktop
        .send_text(&gid, "before pairing", None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop_publishes().await;

    let laptop = fleet.laptop().await;
    assert!(laptop.store_group(&gid).unwrap().is_none());
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();

    // The same group, at the same epoch, without anyone being invited.
    let seeded = laptop.store_group(&gid).unwrap().expect("the group came");
    let at_desktop = fleet.desktop.store_group(&gid).unwrap().unwrap();
    assert_eq!(seeded.status, "active");
    assert_eq!(seeded.epoch, at_desktop.epoch);
    assert_eq!(seeded.coordinator_pubkey, fleet.coordinator_pk);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Shared"));
    assert_eq!(seeded.fetch_cursor, at_desktop.fetch_cursor);
    assert!(fleet.bob.pubkey_hex() == seeded.other_member.as_deref().unwrap_or_default());

    // It reads from the document's cursor on: what came before is not
    // fetched again, what comes after is read.
    fleet.bob.send_text(&gid, "from bob", None).await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert_eq!(texts(&laptop, &gid), vec!["from bob"]);

    // And it sends as Alice, which Bob and the desktop read.
    laptop
        .send_text(&gid, "from the laptop", None)
        .await
        .unwrap();
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    assert!(texts(&fleet.bob, &gid).contains(&"from the laptop".to_string()));
    assert!(texts(&fleet.desktop, &gid).contains(&"from the laptop".to_string()));

    // Reading the same tip again changes nothing.
    let again = laptop.reconcile_tip().await.unwrap();
    assert!(again.found);
    assert!(again.seeded.is_empty() && again.advanced.is_empty() && again.unresolved.is_empty());
}

#[tokio::test]
async fn a_siblings_commit_is_taken_from_its_document_and_never_undone() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let first = fleet.desktop_publishes().await;
    let laptop = fleet.laptop().await;
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    let epoch_before = laptop.store_group(&gid).unwrap().unwrap().epoch;

    // The desktop renames the group. The laptop cannot take that commit
    // from the stream: it is from its own leaf.
    fleet
        .desktop
        .update_group_metadata(&gid, Some("Renamed"), None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Shared"));

    // The desktop's next document moves it forward.
    let second = fleet.desktop_publishes().await;
    let taken = laptop.reconcile_tip().await.unwrap();
    assert_eq!(taken.advanced, vec![gid.clone()]);
    let record = laptop.store_group(&gid).unwrap().unwrap();
    assert_eq!(record.epoch, epoch_before + 1);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Renamed"));

    // What Bob sends now, the laptop reads, and what it sends Bob reads.
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .send_text(&gid, "after the rename", None)
        .await
        .unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(texts(&laptop, &gid).contains(&"after the rename".to_string()));
    laptop
        .send_text(&gid, "laptop, renamed", None)
        .await
        .unwrap();
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert!(texts(&fleet.bob, &gid).contains(&"laptop, renamed".to_string()));

    // A tip put back to the first document takes nothing back.
    fleet.publish_tip(&[(&gid, &first)], None).await;
    let replayed = laptop.reconcile_tip().await.unwrap();
    assert!(replayed.advanced.is_empty() && replayed.seeded.is_empty());
    assert_eq!(
        laptop.store_group(&gid).unwrap().unwrap().epoch,
        epoch_before + 1
    );
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Renamed"));
    assert_ne!(first, second);
}

#[tokio::test]
async fn what_the_old_epoch_held_is_read_before_moving_forward() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    fleet.desktop_publishes().await;
    let laptop = fleet.laptop().await;
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();

    // While the laptop sleeps, Bob talks, the desktop renames the group,
    // and Bob talks again.
    fleet
        .bob
        .send_text(&gid, "while asleep", None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet
        .desktop
        .update_group_metadata(&gid, Some("Renamed"), None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop_publishes().await;
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .send_text(&gid, "after the rename", None)
        .await
        .unwrap();

    // Waking, the laptop reads both: the first with the epoch it was in,
    // the second with the one the document brings.
    let taken = laptop.reconcile_tip().await.unwrap();
    assert_eq!(taken.advanced, vec![gid.clone()]);
    assert_eq!(
        texts(&laptop, &gid),
        vec!["while asleep", "after the rename"]
    );
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Renamed"));
    // Nothing is left saying a message could not be read.
    let lines = laptop.store_messages(&gid).unwrap();
    assert!(
        !lines
            .iter()
            .any(|m| m.event_id.starts_with(UNREADABLE_EVENT_PREFIX)),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_document_that_cannot_be_fetched_is_tried_again() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let doc = Document::Group(fleet.group_document(&fleet.desktop, &gid));
    let sealed = fleet.sealed(&doc);
    let address = document_address(&sealed);
    // The tip names it before the server has it.
    fleet.publish_tip(&[(&gid, &address)], None).await;
    let laptop = fleet.laptop().await;
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    assert!(laptop.store_group(&gid).unwrap().is_none());
    let missing = laptop.reconcile_tip().await.unwrap();
    assert_eq!(missing.unresolved, vec![gid.clone()]);

    // Once it is there, the same tip brings the group.
    BlossomClient::new()
        .unwrap()
        .upload(&fleet.media, sealed.as_bytes(), None)
        .await
        .unwrap();
    let found = laptop.reconcile_tip().await.unwrap();
    assert_eq!(found.seeded, vec![gid.clone()]);
    assert!(laptop.store_group(&gid).unwrap().is_some());
}

#[tokio::test]
async fn a_document_holding_another_accounts_place_is_refused() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    // Bob's state of the group, listed in Alice's tip.
    let bobs = Document::Group(fleet.group_document(&fleet.bob, &gid));
    let address = fleet.upload(&bobs).await;
    fleet.publish_tip(&[(&gid, &address)], None).await;
    let laptop = fleet.laptop().await;
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    assert!(laptop.store_group(&gid).unwrap().is_none());
    assert_eq!(laptop.reconcile_tip().await.unwrap().unresolved, vec![gid]);
}

#[tokio::test]
async fn a_tombstone_stops_the_group_being_followed_until_a_later_epoch() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let live = fleet.desktop_publishes().await;
    let laptop = fleet.laptop().await;
    laptop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    let epoch = laptop.store_group(&gid).unwrap().unwrap().epoch;

    // A tombstone below the laptop's epoch is stale and ignored.
    if epoch > 0 {
        let stale = Document::Meta(MetaDocument::new(
            vec![Tombstone {
                gid: gid.clone(),
                epoch: epoch - 1,
            }],
            0,
        ));
        let meta = fleet.upload(&stale).await;
        fleet.publish_tip(&[], Some(&meta)).await;
        assert!(laptop.reconcile_tip().await.unwrap().dropped.is_empty());
        assert_eq!(laptop.store_group(&gid).unwrap().unwrap().status, "active");
    }

    // The desktop stops following the group at this epoch.
    let tomb = Document::Meta(MetaDocument::new(
        vec![Tombstone {
            gid: gid.clone(),
            epoch,
        }],
        0,
    ));
    let meta = fleet.upload(&tomb).await;
    fleet.publish_tip(&[], Some(&meta)).await;
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().dropped,
        vec![gid.clone()]
    );
    assert_eq!(laptop.store_group(&gid).unwrap().unwrap().status, "left");

    // A document at that epoch does not bring it back.
    fleet.publish_tip(&[(&gid, &live)], Some(&meta)).await;
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(laptop.store_group(&gid).unwrap().unwrap().status, "left");

    // A later one does: someone changed the group after it was put away.
    fleet
        .desktop
        .update_group_metadata(&gid, Some("Back"), None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    let later = fleet
        .upload(&Document::Group(fleet.group_document(&fleet.desktop, &gid)))
        .await;
    fleet.publish_tip(&[(&gid, &later)], None).await;
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().advanced,
        vec![gid.clone()]
    );
    let back = laptop.store_group(&gid).unwrap().unwrap();
    assert_eq!(back.status, "active");
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Back"));
}

#[tokio::test]
async fn turning_sync_on_again_takes_the_tip_that_is_there() {
    let fleet = fleet().await;
    let desktop = &fleet.desktop;
    desktop
        .set_md_relays(vec![fleet.tip_relay.clone()])
        .unwrap();
    desktop.enable_multi_device().await.unwrap();
    let cfg = desktop.md_config().unwrap();
    assert!(cfg.enabled);

    // Another app of the account lists the group in the tip at this address.
    let doc = Document::Group(fleet.group_document(desktop, &fleet.gid));
    let other = DekSeal::from_secret_hex(&cfg.dek_hex).unwrap();
    let sealed = other.seal(&doc.to_json()).unwrap();
    BlossomClient::new()
        .unwrap()
        .upload(&fleet.media, sealed.as_bytes(), None)
        .await
        .unwrap();
    let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
    let listed = TipContents {
        groups: vec![TipGroupEntry {
            gid: fleet.gid.clone(),
            address: document_address(&sealed),
        }],
        meta: None,
        dek_private_key_hex: Some(cfg.dek_hex.clone()),
        servers: vec![fleet.media.clone()],
    };
    let tip = Tip::build(&fleet.owner, &eph, &cfg.d_tag, &listed, 1_900_000_000).unwrap();
    RelayPool::new(None)
        .publish(
            std::slice::from_ref(&fleet.tip_relay),
            tip.clone(),
            Duration::from_secs(5),
        )
        .await
        .unwrap();

    desktop.disable_multi_device().unwrap();
    desktop.enable_multi_device().await.unwrap();

    // The tip on the relay is still the one that lists the group.
    let (found, _) = RelayPool::new(None)
        .query_replaceable_with_answered(
            std::slice::from_ref(&fleet.tip_relay),
            eph.public_key_hex(),
            TIP_OUTER_KIND,
            &cfg.d_tag,
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(found.unwrap().id, tip.id, "the tip was written over");
}
