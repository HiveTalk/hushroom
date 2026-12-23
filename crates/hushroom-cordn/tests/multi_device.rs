//! One account on two devices (Cordn multi-device): what one device
//! publishes of its groups, the other takes in. The desktop's documents and
//! tip are written here as the spec has them; the laptop pairs with the
//! desktop's code and reads them, over a real WebSocket relay and Blossom
//! server, with the groups' streams on a fake coordinator.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hushroom_cordn::blossom::BlossomClient;
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay, PostFault};
use hushroom_cordn::md::documents::LastResortKeyPackageEntry;
use hushroom_cordn::md::{
    DekSeal, Document, GroupDocument, MetaDocument, Naddr, TIP_OUTER_KIND, Tip, TipContents,
    TipGroupEntry, Tombstone, decode_connection_string, document_address, encode_connection_string,
};
use hushroom_cordn::mls::codecs::CordnGroup;
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::nostr::relay::{RelayPool, now_unix_secs};
use hushroom_cordn::nostr::signer::AccountSigner;
use hushroom_cordn::runtime::{
    AccountRuntime, BEHIND_CHANGE_ERROR, CLEANUP_GRACE_MS, FORK_ADOPTED_NOTICE, FORK_KEPT_NOTICE,
    LOST_TO_SIBLING_NOTICE, Repair, SIBLING_SEND_NOTICE, SYNC_STOPPED_SHOW_AFTER_MS,
    TransportOverride, UNDONE_CHANGE_NOTICE, UNREADABLE_EVENT_PREFIX,
};
use hushroom_cordn::store::CordnStore;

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
    /// While on, the tip relay keeps what it is sent without answering.
    tip_quiet: Arc<std::sync::atomic::AtomicBool>,
    media: String,
    eph: NostrKeys,
    d_tag: String,
    dek: DekSeal,
    clock: AtomicI64,
    dirs: Vec<tempfile::TempDir>,
    /// Who signed each upload to `media`.
    signers: Arc<Mutex<Vec<String>>>,
}

async fn fleet() -> Fleet {
    let relay = Arc::new(InMemoryRelay::new());
    let coordinator = FakeCordnServer::start(relay.clone());
    let coordinator_pk = coordinator.keys.public_key_hex().to_string();
    let owner = NostrKeys::generate();
    let dirs = vec![tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let (media, signers) = blossom::start_recording().await;
    CordnStore::open(dirs[0].path())
        .unwrap()
        .set_blossom_servers(std::slice::from_ref(&media))
        .unwrap();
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
    let (tip_relay, tip_quiet) = nostr_relay::start_switchable().await;
    Fleet {
        owner,
        desktop,
        bob,
        gid: created.gid,
        coordinator_pk,
        relay,
        _coordinator: coordinator,
        tip_relay,
        tip_quiet,
        media,
        signers,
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
        CordnStore::open(dir.path())
            .unwrap()
            .set_blossom_servers(std::slice::from_ref(&self.media))
            .unwrap();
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

/// A pairing code's tip is sealed to the account that made it: another
/// account's device cannot open it, is told so without guessing at
/// damage, and stays unpaired.
#[tokio::test]
async fn a_pairing_code_of_another_account_is_refused() {
    let fleet = fleet().await;
    fleet.desktop_publishes().await;

    let dir = tempfile::tempdir().unwrap();
    let stranger = AccountRuntime::create_identity(
        dir.path(),
        None,
        TransportOverride::Fixed(fleet.relay.clone()),
    )
    .unwrap();
    let err = stranger
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("another account"), "{err}");
    let cfg = stranger.md_config().unwrap();
    assert!(!cfg.enabled);
    assert!(cfg.connection_string.is_none());
    assert!(cfg.dek_hex.is_empty());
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

#[tokio::test]
async fn an_unlinked_device_forgets_the_pairing_and_starts_fresh() {
    let fleet = fleet().await;
    let desktop = &fleet.desktop;
    fleet.desktop_publishes().await;
    desktop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    let cfg = desktop.md_config().unwrap();
    assert!(cfg.enabled && !cfg.eph_hex.is_empty());
    let (eph, d_tag) = (cfg.eph_hex.clone(), cfg.d_tag.clone());

    desktop.unlink_multi_device().unwrap();
    let cfg = desktop.md_config().unwrap();
    assert!(!cfg.enabled);
    assert!(
        cfg.eph_hex.is_empty() && cfg.d_tag.is_empty() && cfg.dek_hex.is_empty(),
        "the pairing's keys and address were kept: {cfg:?}"
    );
    assert!(
        cfg.connection_string.is_none(),
        "the old connection string was kept"
    );
    assert!(
        cfg.retired.iter().any(|r| r.eph_hex == eph),
        "the old tip key was not kept for deleting what it uploaded"
    );

    // Enabling again makes a new pairing, not the one just let go.
    desktop
        .set_md_relays(vec![fleet.tip_relay.clone()])
        .unwrap();
    desktop.enable_multi_device().await.unwrap();
    let cfg2 = desktop.md_config().unwrap();
    assert!(cfg2.enabled);
    assert_ne!(cfg2.eph_hex, eph, "the unlinked tip key came back");
    assert_ne!(cfg2.d_tag, d_tag, "the unlinked tip address came back");
}

#[tokio::test]
async fn the_dev_mode_setting_and_the_tip_read_history_are_kept() {
    let fleet = fleet().await;
    let desktop = &fleet.desktop;
    fleet.desktop_publishes().await;
    desktop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();

    desktop.set_md_dev_mode(true).unwrap();
    assert!(desktop.md_config().unwrap().dev_mode);

    // A read of the tip leaves a sighting; the same tip read again updates
    // the sighting rather than adding another.
    desktop.reconcile_tip().await.unwrap();
    let info = desktop.md_dev_info().unwrap();
    assert_eq!(info.tip_history.len(), 1);
    assert!(!info.tip_history[0].event_id.is_empty());
    assert!(info.tip_history[0].opened);
    assert_eq!(info.tip_history[0].groups, 1);
    let seen_ms = info.tip_history[0].seen_ms;

    desktop.reconcile_tip().await.unwrap();
    let info = desktop.md_dev_info().unwrap();
    assert_eq!(info.tip_history.len(), 1, "the same tip was listed twice");
    assert!(info.tip_history[0].seen_ms >= seen_ms);

    // A different tip is another entry, newest first: one published newer
    // than this device's own, which wins otherwise.
    let newer = TipContents {
        groups: Vec::new(),
        meta: None,
        dek_private_key_hex: Some(fleet.dek.dek_private_key_hex()),
        servers: vec![fleet.media.clone()],
    };
    let tip = Tip::build(
        &fleet.owner,
        &fleet.eph,
        &fleet.d_tag,
        &newer,
        now_unix_secs() + 60,
    )
    .unwrap();
    RelayPool::new(None)
        .publish(
            std::slice::from_ref(&fleet.tip_relay),
            tip.clone(),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    desktop.reconcile_tip().await.unwrap();
    let info = desktop.md_dev_info().unwrap();
    assert_eq!(info.tip_history.len(), 2);
    assert_eq!(
        info.tip_history[0].event_id, tip.id,
        "the newer read did not move to the front"
    );

    desktop.set_md_dev_mode(false).unwrap();
    assert!(!desktop.md_config().unwrap().dev_mode);
}

// Stage 2: each device publishes what it has for the others.

impl Fleet {
    /// Turns sync on at `device`, on the fleet's relay; its pairing code.
    async fn turn_on_sync(&self, device: &AccountRuntime) -> String {
        device.set_md_relays(vec![self.tip_relay.clone()]).unwrap();
        device.enable_multi_device().await.unwrap()
    }

    /// The document at `address`, opened with `device`'s document key.
    async fn document(&self, device: &AccountRuntime, address: &str) -> Document {
        let bytes = BlossomClient::new()
            .unwrap()
            .fetch(&format!("{}/{address}", self.media))
            .await
            .unwrap();
        let dek = DekSeal::from_secret_hex(&device.md_config().unwrap().dek_hex).unwrap();
        Document::parse(&dek.open(std::str::from_utf8(&bytes).unwrap()).unwrap()).unwrap()
    }

    /// The group document at `address`.
    async fn group_doc(&self, device: &AccountRuntime, address: &str) -> GroupDocument {
        match self.document(device, address).await {
            Document::Group(doc) => doc,
            other => panic!("not a group document: {other:?}"),
        }
    }

    async fn rename(&self, device: &AccountRuntime, to: &str) {
        device
            .update_group_metadata(&self.gid, Some(to), None)
            .await
            .unwrap();
        device.catch_up_group(&self.gid).await.unwrap();
    }
}

fn epoch(device: &AccountRuntime, gid: &str) -> u64 {
    device.store_group(gid).unwrap().unwrap().epoch
}

#[tokio::test]
async fn a_device_turning_sync_on_publishes_its_groups_for_the_next() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let seeded = laptop
        .store_group(&gid)
        .unwrap()
        .expect("the desktop's group came");
    assert_eq!(seeded.epoch, epoch(&fleet.desktop, &gid));
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Shared"));

    fleet.bob.send_text(&gid, "from bob", None).await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert_eq!(texts(&laptop, &gid), vec!["from bob"]);
    laptop
        .send_text(&gid, "from the laptop", None)
        .await
        .unwrap();
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert!(texts(&fleet.bob, &gid).contains(&"from the laptop".to_string()));

    // Every upload was signed by the tip's throwaway key, never the
    // account's.
    let signers = fleet.signers.lock().unwrap().clone();
    assert!(!signers.is_empty());
    assert!(
        signers
            .iter()
            .all(|pk| pk != fleet.desktop.pubkey_hex().as_str()),
        "{signers:?}"
    );
}

#[tokio::test]
async fn a_commit_on_either_device_reaches_the_other() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let start = epoch(&laptop, &gid);

    // The desktop renames; what it publishes moves the laptop on.
    fleet.rename(&fleet.desktop, "From the desktop").await;
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    let first = sent.groups[0].1.clone();
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().advanced,
        vec![gid.clone()]
    );
    assert_eq!(epoch(&laptop, &gid), start + 1);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("From the desktop"));

    // The laptop renames; what it publishes moves the desktop on, chained
    // to the desktop's document.
    fleet.rename(&laptop, "From the laptop").await;
    let sent = laptop.publish_multi_device().await.unwrap();
    let second = sent.groups[0].1.clone();
    assert_eq!(
        fleet.group_doc(&laptop, &second).await.prev.as_deref(),
        Some(first.as_str())
    );
    assert_eq!(
        fleet.desktop.reconcile_tip().await.unwrap().advanced,
        vec![gid.clone()]
    );
    assert_eq!(epoch(&fleet.desktop, &gid), start + 2);
    assert_eq!(
        name(&fleet.desktop, &gid).as_deref(),
        Some("From the laptop")
    );

    // Both still talk with Bob.
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(name(&fleet.bob, &gid).as_deref(), Some("From the laptop"));
    fleet.bob.send_text(&gid, "to both", None).await.unwrap();
    for device in [&fleet.desktop, &laptop] {
        device.catch_up_group(&gid).await.unwrap();
        assert!(texts(device, &gid).contains(&"to both".to_string()));
    }
    fleet
        .desktop
        .send_text(&gid, "desktop again", None)
        .await
        .unwrap();
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert!(texts(&fleet.bob, &gid).contains(&"desktop again".to_string()));

    // With nothing new, nothing goes out.
    let idle = fleet.desktop.publish_multi_device().await.unwrap();
    assert!(idle.groups.is_empty() && idle.meta.is_none(), "{idle:?}");
}

#[tokio::test]
async fn the_commit_point_goes_out_under_the_live_state() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    // The desktop renames, then reads a message of Bob's before it
    // publishes: its state is past the commit.
    fleet.rename(&fleet.desktop, "Renamed").await;
    let landed_at = fleet
        .desktop
        .store_group(&gid)
        .unwrap()
        .unwrap()
        .fetch_cursor;
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .send_text(&gid, "after the rename", None)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    let live_at = fleet
        .desktop
        .store_group(&gid)
        .unwrap()
        .unwrap()
        .fetch_cursor;
    assert!(live_at > landed_at);

    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    let live = fleet.group_doc(&fleet.desktop, &sent.groups[0].1).await;
    assert_eq!(live.cursor, live_at);
    let point = fleet
        .group_doc(&fleet.desktop, live.prev.as_deref().expect("chained"))
        .await;
    assert_eq!(point.cursor, landed_at);
    let point_epoch = CordnGroup::from_ts_mls_client_state(
        &point.client_state_bytes().unwrap(),
        &Default::default(),
    )
    .unwrap()
    .epoch();
    assert_eq!(point_epoch, epoch(&fleet.desktop, &gid));

    // The laptop, behind, moves on: through the commit point it reads Bob's
    // message before the live document's cursor, then what comes next.
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().advanced,
        vec![gid.clone()]
    );
    assert!(texts(&laptop, &gid).contains(&"after the rename".to_string()));
    assert_eq!(notices(&laptop, &gid), 0);
    fleet.bob.send_text(&gid, "next", None).await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(texts(&laptop, &gid).contains(&"next".to_string()));
}

#[tokio::test]
async fn nothing_goes_out_while_the_tip_cannot_be_read() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    // With the tip's relay out of reach, a rename waits.
    fleet
        .desktop
        .set_md_relays(vec!["ws://127.0.0.1:9".into()])
        .unwrap();
    fleet.rename(&fleet.desktop, "Offline rename").await;
    let waited = fleet.desktop.publish_multi_device().await.unwrap();
    assert!(
        waited.deferred.is_some() && waited.groups.is_empty(),
        "{waited:?}"
    );

    // Back in reach, it goes out.
    fleet
        .desktop
        .set_md_relays(vec![fleet.tip_relay.clone()])
        .unwrap();
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Offline rename"));
}

#[tokio::test]
async fn groups_each_device_starts_are_all_listed() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let coordinator = fleet.coordinator_pk.clone();
    let made_on_laptop = laptop
        .create_group(Some(&coordinator), "Laptop's", "", vec![], None)
        .await
        .unwrap()
        .gid;
    let made_on_desktop = fleet
        .desktop
        .create_group(Some(&coordinator), "Desktop's", "", vec![], None)
        .await
        .unwrap()
        .gid;
    laptop.publish_multi_device().await.unwrap();
    // The desktop reads the laptop's tip before it writes its own.
    fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(
        name(&fleet.desktop, &made_on_laptop).as_deref(),
        Some("Laptop's")
    );
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(
        name(&laptop, &made_on_desktop).as_deref(),
        Some("Desktop's")
    );
    for device in [&fleet.desktop, &laptop] {
        for gid in [&fleet.gid, &made_on_laptop, &made_on_desktop] {
            assert_eq!(device.store_group(gid).unwrap().unwrap().status, "active");
        }
    }
}

#[tokio::test]
async fn a_group_left_on_one_device_is_left_on_the_other() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    fleet.desktop.leave_group(&gid).await.unwrap();
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(sent.dropped, vec![gid.clone()], "{sent:?}");
    let meta = match fleet
        .document(&fleet.desktop, sent.meta.as_deref().unwrap())
        .await
    {
        Document::Meta(meta) => meta,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        meta.removed,
        vec![Tombstone {
            gid: gid.clone(),
            epoch: epoch(&fleet.desktop, &gid)
        }]
    );
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().dropped,
        vec![gid.clone()]
    );
    assert_eq!(laptop.store_group(&gid).unwrap().unwrap().status, "left");
    // Publishing again changes nothing.
    let idle = laptop.publish_multi_device().await.unwrap();
    assert!(idle.groups.is_empty() && idle.meta.is_none(), "{idle:?}");
}

#[tokio::test]
async fn another_apps_last_resort_key_package_is_taken_in_and_carried_forward() {
    let fleet = fleet().await;
    let gid = fleet.gid.clone();
    fleet.turn_on_sync(&fleet.desktop).await;
    let cfg = fleet.desktop.md_config().unwrap();
    let dek = DekSeal::from_secret_hex(&cfg.dek_hex).unwrap();
    let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();

    // Another app of the account puts its last-resort key package in the
    // meta document.
    let b64 =
        |bytes: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
    let made =
        hushroom_cordn::mls::codecs::generate_cordn_key_package(fleet.owner.public_key_hex(), true)
            .unwrap();
    let entry = LastResortKeyPackageEntry {
        key_package: b64(&made.kp_bytes),
        private_key_package: b64(&made.bundle_bytes),
        coordinators: Some(vec![fleet.coordinator_pk.clone()]),
    };
    let meta = MetaDocument {
        last_resort_key_package: Some(entry.clone()),
        ..MetaDocument::new(Vec::new(), 0)
    };
    let sealed = dek.seal(&Document::Meta(meta).to_json()).unwrap();
    BlossomClient::new()
        .unwrap()
        .upload(&fleet.media, sealed.as_bytes(), None)
        .await
        .unwrap();
    let group_doc = Document::Group(fleet.group_document(&fleet.desktop, &gid));
    let group_sealed = dek.seal(&group_doc.to_json()).unwrap();
    BlossomClient::new()
        .unwrap()
        .upload(&fleet.media, group_sealed.as_bytes(), None)
        .await
        .unwrap();
    let listed = TipContents {
        groups: vec![TipGroupEntry {
            gid: gid.clone(),
            address: document_address(&group_sealed),
        }],
        meta: Some(document_address(&sealed)),
        dek_private_key_hex: Some(cfg.dek_hex.clone()),
        servers: vec![fleet.media.clone()],
    };
    let tip = Tip::build(&fleet.owner, &eph, &cfg.d_tag, &listed, 1_900_000_000).unwrap();
    RelayPool::new(None)
        .publish(
            std::slice::from_ref(&fleet.tip_relay),
            tip,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

    // The desktop takes the package in, and leaves the group: its meta
    // document carries the tombstone and the other app's key package.
    fleet.desktop.reconcile_tip().await.unwrap();
    assert!(
        last_resorts(&fleet.desktop).contains(&made.kp_ref_hex),
        "the other app's package was not taken in"
    );
    fleet.desktop.leave_group(&gid).await.unwrap();
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    let meta = match fleet
        .document(&fleet.desktop, sent.meta.as_deref().unwrap())
        .await
    {
        Document::Meta(meta) => meta,
        other => panic!("{other:?}"),
    };
    assert_eq!(meta.last_resort_key_package, Some(entry));
    assert_eq!(meta.removed.len(), 1);
}

impl Fleet {
    /// What the tip `device` follows lists, opened with the account's key.
    async fn tip_now(&self, device: &AccountRuntime) -> TipContents {
        let cfg = device.md_config().unwrap();
        let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
        let (found, _) = RelayPool::new(None)
            .query_replaceable_with_answered(
                std::slice::from_ref(&self.tip_relay),
                eph.public_key_hex(),
                TIP_OUTER_KIND,
                &cfg.d_tag,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let signer =
            AccountSigner::from(NostrKeys::parse_secret(&self.owner.secret_hex()).unwrap());
        Tip::open_with_signer(&found.expect("a tip"), &signer)
            .await
            .expect("the tip opens")
    }

    /// Publishes `contents` as the tip, as another app of the account would.
    async fn put_tip(&self, contents: &TipContents) {
        // Later than whatever tip is there: one of the same second may lose.
        let (found, _) = RelayPool::new(None)
            .query_replaceable_with_answered(
                std::slice::from_ref(&self.tip_relay),
                self.eph.public_key_hex(),
                TIP_OUTER_KIND,
                &self.d_tag,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let at = found.map_or(self.clock.fetch_add(1, Ordering::SeqCst), |e| {
            e.created_at + 1
        });
        let tip = Tip::build(&self.owner, &self.eph, &self.d_tag, contents, at).unwrap();
        RelayPool::new(None)
            .publish(
                std::slice::from_ref(&self.tip_relay),
                tip,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_publish_keeps_the_document_key_the_tip_has() {
    let fleet = fleet().await;
    let gid = fleet.gid.clone();
    // A tip without a document key, as the reference client makes them.
    fleet
        .put_tip(&TipContents {
            groups: Vec::new(),
            meta: None,
            dek_private_key_hex: None,
            servers: vec![fleet.media.clone()],
        })
        .await;
    fleet
        .desktop
        .pair_multi_device(&fleet.pairing_code())
        .await
        .unwrap();
    assert!(fleet.desktop.md_config().unwrap().owner_sealed);
    let tip = fleet.tip_now(&fleet.desktop).await;
    assert_eq!(tip.dek_private_key_hex, None, "a key was added to the tip");
    assert_eq!(tip.groups.len(), 1, "{tip:?}");

    // Another app gives the tip a document key, sealing its documents to it.
    let mut keyed = tip.clone();
    keyed.dek_private_key_hex = Some(fleet.dek.dek_private_key_hex());
    let theirs = Document::Group(fleet.group_document(&fleet.desktop, &gid));
    keyed.groups[0].address = fleet.upload(&theirs).await;
    fleet.put_tip(&keyed).await;

    // The desktop renames and publishes: the tip keeps that key, and the
    // desktop's document opens with it.
    fleet.rename(&fleet.desktop, "Keyed").await;
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    let tip = fleet.tip_now(&fleet.desktop).await;
    assert_eq!(
        tip.dek_private_key_hex,
        Some(fleet.dek.dek_private_key_hex())
    );
    let bytes = BlossomClient::new()
        .unwrap()
        .fetch(&format!("{}/{}", fleet.media, tip.groups[0].address))
        .await
        .unwrap();
    let opened = fleet
        .dek
        .open(std::str::from_utf8(&bytes).unwrap())
        .unwrap();
    assert!(matches!(
        Document::parse(&opened).unwrap(),
        Document::Group(_)
    ));
    // And the desktop has taken the key, so folders sync now too.
    let cfg = fleet.desktop.md_config().unwrap();
    assert!(!cfg.owner_sealed);
    assert_eq!(cfg.dek_hex, fleet.dek.dek_private_key_hex());
}

#[tokio::test]
async fn two_devices_publishing_at_once_both_end_up_listed() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let coordinator = fleet.coordinator_pk.clone();
    let on_laptop = laptop
        .create_group(Some(&coordinator), "Laptop's", "", vec![], None)
        .await
        .unwrap()
        .gid;
    let on_desktop = fleet
        .desktop
        .create_group(Some(&coordinator), "Desktop's", "", vec![], None)
        .await
        .unwrap()
        .gid;
    let (a, b) = tokio::join!(
        fleet.desktop.publish_multi_device(),
        laptop.publish_multi_device()
    );
    a.unwrap();
    b.unwrap();
    // Whichever tip won, the next publish of each puts back what it lost.
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.publish_multi_device().await.unwrap();
    fleet.desktop.reconcile_tip().await.unwrap();
    let listed: Vec<String> = fleet
        .tip_now(&fleet.desktop)
        .await
        .groups
        .into_iter()
        .map(|e| e.gid)
        .collect();
    for gid in [&fleet.gid, &on_laptop, &on_desktop] {
        assert!(listed.contains(gid), "{gid} missing from {listed:?}");
        for device in [&fleet.desktop, &laptop] {
            assert_eq!(device.store_group(gid).unwrap().unwrap().status, "active");
        }
    }
}

/// Waits up to ten seconds for `check` to hold.
async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..100 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not happen within ten seconds");
}

#[tokio::test]
async fn a_following_device_takes_in_the_tip_as_it_changes() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let _follow = laptop.start_multi_device_follow();

    // A group made on the desktop shows on the laptop, with no sync asked for.
    let coordinator = fleet.coordinator_pk.clone();
    let made = fleet
        .desktop
        .create_group(Some(&coordinator), "Made", "", vec![], None)
        .await
        .unwrap()
        .gid;
    fleet.desktop.publish_multi_device().await.unwrap();
    eventually("the new group reaching the laptop", || {
        laptop.store_group(&made).unwrap().is_some()
    })
    .await;

    // And one left on the desktop is left on the laptop.
    fleet.desktop.leave_group(&gid).await.unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    eventually("the leave reaching the laptop", || {
        laptop.store_group(&gid).unwrap().unwrap().status == "left"
    })
    .await;
}

/// How many lines say a message could not be read here.
fn notices(runtime: &AccountRuntime, gid: &str) -> usize {
    runtime
        .store_messages(gid)
        .unwrap()
        .iter()
        .filter(|m| m.event_id.starts_with(UNREADABLE_EVENT_PREFIX))
        .count()
}

/// Bob reads the group, then sends `text` in it.
async fn bob_says(fleet: &Fleet, text: &str) {
    fleet.bob.catch_up_group(&fleet.gid).await.unwrap();
    fleet.bob.send_text(&fleet.gid, text, None).await.unwrap();
}

#[tokio::test]
async fn a_device_away_through_two_commits_reads_what_was_sent_in_each() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let start = epoch(&laptop, &gid);

    // While the laptop is away the desktop commits twice, Bob speaking
    // after each, and the desktop reads all of it before it publishes.
    fleet.rename(&fleet.desktop, "One").await;
    bob_says(&fleet, "in the first").await;
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.rename(&fleet.desktop, "Two").await;
    bob_says(&fleet, "in the second").await;
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();

    // The laptop walks back to each commit and reads each epoch with its
    // own state: nothing is lost, and nothing says so.
    assert_eq!(
        laptop.reconcile_tip().await.unwrap().advanced,
        vec![gid.clone()]
    );
    assert_eq!(epoch(&laptop, &gid), start + 2);
    let read = texts(&laptop, &gid);
    for said in ["in the first", "in the second"] {
        assert!(
            read.contains(&said.to_string()),
            "{said} missing from {read:?}"
        );
    }
    assert_eq!(notices(&laptop, &gid), 0);
    // And it goes on in step with the group.
    bob_says(&fleet, "after").await;
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(texts(&laptop, &gid).contains(&"after".to_string()));
    laptop
        .send_text(&gid, "from the laptop", None)
        .await
        .unwrap();
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert!(texts(&fleet.bob, &gid).contains(&"from the laptop".to_string()));
}

#[tokio::test]
async fn a_message_another_device_has_the_key_to_waits_for_it() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let _follow = laptop.start_multi_device_follow();

    // The desktop renames and Bob speaks in the new epoch, before the
    // desktop has published: the laptop cannot open it yet.
    fleet.rename(&fleet.desktop, "Moved on").await;
    bob_says(&fleet, "in the new epoch").await;
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(!texts(&laptop, &gid).contains(&"in the new epoch".to_string()));
    assert_eq!(notices(&laptop, &gid), 0, "a held message was given up");

    // Behind, the laptop makes no change of its own.
    let refused = laptop
        .update_group_metadata(&gid, Some("Split"), None)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains(BEHIND_CHANGE_ERROR),
        "{refused}"
    );

    // The desktop publishes; the laptop takes it in as it comes and reads
    // the message, with no sync asked for and nothing said lost.
    fleet.desktop.publish_multi_device().await.unwrap();
    eventually("the held message being read", || {
        texts(&laptop, &gid).contains(&"in the new epoch".to_string())
    })
    .await;
    assert_eq!(notices(&laptop, &gid), 0);
    laptop
        .update_group_metadata(&gid, Some("From the laptop"), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_message_nothing_opens_is_given_up_once_the_tip_has_nothing_newer() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    // Bytes no state opens, then a message that does.
    fleet
        ._coordinator
        .post_raw(&gid, "bm90IGEgbWVzc2FnZQ==")
        .await;
    bob_says(&fleet, "after the noise").await;

    // Held at first: the tip may have the state that opens it.
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(!texts(&laptop, &gid).contains(&"after the noise".to_string()));
    assert_eq!(notices(&laptop, &gid), 0);

    // The tip has nothing newer: it is given up, said, and read past.
    laptop.reconcile_tip().await.unwrap();
    assert!(texts(&laptop, &gid).contains(&"after the noise".to_string()));
    assert_eq!(notices(&laptop, &gid), 1);
    // No other device moved the group on: sync has not stopped.
    assert_eq!(laptop.md_sync_stopped().unwrap(), None);
}

#[tokio::test]
async fn runs_of_bytes_nothing_opens_cost_one_read_of_the_tip() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    // Runs of noise of every length between Bob's messages, in an order
    // fixed by the seed.
    let mut seed: u64 = std::env::var("HUSHROOM_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5eed);
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut said = Vec::new();
    let mut runs = 0;
    for n in 0..12 {
        let noise = next() % 4;
        if noise > 0 {
            runs += 1;
        }
        for _ in 0..noise {
            let len = 1 + (next() % 200) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
            fleet._coordinator.post_raw(&gid, &b64).await;
        }
        let text = format!("said {n}");
        bob_says(&fleet, &text).await;
        said.push(text);
    }

    laptop.catch_up_group(&gid).await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    let read = texts(&laptop, &gid);
    for text in &said {
        assert!(read.contains(text), "{text} missing from {read:?}");
    }
    assert!(
        notices(&laptop, &gid) <= runs,
        "more than one line for each run"
    );
}

#[tokio::test]
async fn a_stream_opening_after_another_device_moved_on_reads_the_tip_first() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    fleet.rename(&fleet.desktop, "Before the laptop woke").await;
    bob_says(&fleet, "while it slept").await;
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();

    // Only the coordinator's stream runs: it reads the tip before it reads.
    let _stream = laptop
        .start_stream_loop(fleet.coordinator_pk.clone())
        .await
        .unwrap();
    eventually("the message read from the stream", || {
        texts(&laptop, &gid).contains(&"while it slept".to_string())
    })
    .await;
    assert_eq!(notices(&laptop, &gid), 0);
    assert_eq!(
        name(&laptop, &gid).as_deref(),
        Some("Before the laptop woke")
    );
}

/// The epoch fingerprint of `device`'s state of the group (10).
fn fingerprint(device: &AccountRuntime, gid: &str) -> String {
    let record = device.store_group(gid).unwrap().unwrap();
    CordnGroup::restore_snapshot(&record.state_bytes)
        .unwrap()
        .epoch_fingerprint()
}

fn said(device: &AccountRuntime, gid: &str, text: &str) -> usize {
    device
        .store_messages(gid)
        .unwrap()
        .iter()
        .filter(|m| m.content == text)
        .count()
}

/// Everyone reads the group, then each of Alice's devices and Bob say
/// something and the others read it.
async fn all_still_talk(fleet: &Fleet, devices: &[&Arc<AccountRuntime>], tag: &str) {
    let gid = &fleet.gid;
    bob_says(fleet, &format!("bob {tag}")).await;
    for (n, device) in devices.iter().enumerate() {
        device.catch_up_group(gid).await.unwrap();
        assert!(
            texts(device, gid).contains(&format!("bob {tag}")),
            "device {n} did not read Bob"
        );
        let text = format!("device {n} {tag}");
        device.send_text(gid, &text, None).await.unwrap();
        fleet.bob.catch_up_group(gid).await.unwrap();
        assert!(
            texts(&fleet.bob, gid).contains(&text),
            "Bob did not read {text}"
        );
    }
}

#[tokio::test]
async fn two_devices_changing_the_group_at_once_both_follow_the_first() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let _follow = laptop.start_multi_device_follow();
    let before = epoch(&laptop, &gid);

    // The desktop's rename is on its way, and the desktop is told it
    // failed.
    *fleet._coordinator.post_fault.lock().await = PostFault::Held;
    fleet
        .desktop
        .update_group_metadata(&gid, Some("Desktop's name"), None)
        .await
        .unwrap_err();
    *fleet._coordinator.post_fault.lock().await = PostFault::None;

    // The laptop renames from the same epoch, and the desktop's commit
    // reaches the stream just ahead of it. The laptop's change is not
    // made, and it waits for the desktop's state.
    let lost = laptop
        .update_group_metadata(&gid, Some("Laptop's name"), None)
        .await
        .unwrap_err();
    assert!(
        lost.to_string().contains("another of your devices"),
        "{lost}"
    );
    assert_eq!(epoch(&laptop, &gid), before);
    assert_eq!(said(&laptop, &gid, LOST_TO_SIBLING_NOTICE), 0);
    let shown: Vec<String> = laptop
        .store_messages(&gid)
        .unwrap()
        .into_iter()
        .map(|m| m.content)
        .filter(|c| c.contains("Laptop's name"))
        .collect();
    assert!(
        shown.is_empty(),
        "the change that was not made shows: {shown:?}"
    );

    // The desktop's commit is there after all; it takes it and publishes,
    // and the laptop moves to it. Bob is on the same state.
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    assert_eq!(
        name(&fleet.desktop, &gid).as_deref(),
        Some("Desktop's name")
    );
    fleet.desktop.publish_multi_device().await.unwrap();
    eventually("the laptop taking the desktop's change", || {
        name(&laptop, &gid).as_deref() == Some("Desktop's name")
    })
    .await;
    fleet.bob.catch_up_group(&gid).await.unwrap();
    let state = fingerprint(&fleet.desktop, &gid);
    assert_eq!(fingerprint(&laptop, &gid), state);
    assert_eq!(fingerprint(&fleet.bob, &gid), state);
    assert_eq!(notices(&laptop, &gid), 0);
    all_still_talk(&fleet, &[&fleet.desktop, &laptop], "after the race").await;

    // The tip settles: neither device has anything more to send.
    for device in [&fleet.desktop, &laptop] {
        let idle = device.publish_multi_device().await.unwrap();
        assert!(idle.groups.is_empty(), "{idle:?}");
    }
}

impl Fleet {
    /// The desktop and a laptop of Alice's following the fleet's tip,
    /// whose documents are sealed to the fleet's document key, so a test
    /// can put documents in it as another app of the account would.
    async fn on_fleet_tip(&mut self) -> Arc<AccountRuntime> {
        self.put_tip(&TipContents {
            groups: Vec::new(),
            meta: None,
            dek_private_key_hex: Some(self.dek.dek_private_key_hex()),
            servers: vec![self.media.clone()],
        })
        .await;
        self.desktop
            .set_md_relays(vec![self.tip_relay.clone()])
            .unwrap();
        self.desktop
            .pair_multi_device(&self.pairing_code())
            .await
            .unwrap();
        let laptop = self.another_device().await;
        assert_eq!(epoch(&laptop, &self.gid), epoch(&self.desktop, &self.gid));
        laptop
    }

    /// One more device of Alice's, paired with the fleet's tip.
    async fn another_device(&mut self) -> Arc<AccountRuntime> {
        let device = self.laptop().await;
        device.set_md_relays(vec![self.tip_relay.clone()]).unwrap();
        device
            .pair_multi_device(&self.pairing_code())
            .await
            .unwrap();
        device
    }

    /// A document of a branch nobody follows: `device`'s state with a
    /// rename committed on it that never reached the coordinator, as a
    /// device that lost a race and published anyway would put out.
    fn dead_branch(
        &self,
        device: &AccountRuntime,
        name: &str,
        cursor: i64,
        prev: Option<String>,
    ) -> GroupDocument {
        let record = device.store_group(&self.gid).unwrap().unwrap();
        let mut group = CordnGroup::restore_snapshot(&record.state_bytes).unwrap();
        self.dead_from(&mut group, name, cursor, prev)
    }

    fn dead_from(
        &self,
        group: &mut CordnGroup,
        name: &str,
        cursor: i64,
        prev: Option<String>,
    ) -> GroupDocument {
        let mut metadata = group.metadata().unwrap();
        metadata.name = name.into();
        group.commit_metadata(&metadata).unwrap();
        GroupDocument::new(
            &self.gid,
            &self.coordinator_pk,
            Vec::new(),
            &group.ts_mls_client_state().unwrap(),
            cursor,
            prev,
            0,
        )
    }

    /// Puts `doc` in the tip as the group's document; gives its address.
    async fn put_in_tip(&self, doc: &GroupDocument) -> String {
        let address = self.upload(&Document::Group(doc.clone())).await;
        let mut tip = self.tip_now(&self.desktop).await;
        tip.groups.retain(|e| e.gid != self.gid);
        tip.groups.push(TipGroupEntry {
            gid: self.gid.clone(),
            address: address.clone(),
        });
        self.put_tip(&tip).await;
        address
    }

    /// The address of the group's document in the tip now.
    async fn listed(&self) -> String {
        self.tip_now(&self.desktop)
            .await
            .groups
            .into_iter()
            .find(|e| e.gid == self.gid)
            .expect("the group is listed")
            .address
    }

    fn desktop_cursor(&self) -> i64 {
        self.desktop
            .store_group(&self.gid)
            .unwrap()
            .unwrap()
            .fetch_cursor
    }
}

#[tokio::test]
async fn the_device_whose_change_came_first_keeps_it_and_publishes_it_again() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    // A change from the same epoch that never landed, made somewhere else.
    let dead = fleet.dead_branch(&fleet.desktop, "Dead", fleet.desktop_cursor() + 1, None);

    // The desktop's rename lands, with nothing before it; it publishes.
    // Bob speaks, and the desktop reads him.
    fleet.rename(&fleet.desktop, "Live").await;
    fleet.desktop.publish_multi_device().await.unwrap();
    let live = fingerprint(&fleet.desktop, &gid);
    bob_says(&fleet, "after the rename").await;
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    // Then the other branch's document goes in over it.
    fleet.put_in_tip(&dead).await;

    // The desktop keeps its own, says so once, and puts it back.
    fleet.desktop.reconcile_tip().await.unwrap();
    assert_eq!(fingerprint(&fleet.desktop, &gid), live);
    assert_eq!(said(&fleet.desktop, &gid, FORK_KEPT_NOTICE), 1);
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    assert_eq!(sent.groups.len(), 1, "{sent:?}");
    assert_eq!(fleet.listed().await, sent.groups[0].1);

    // The laptop moves to it, through the desktop's own chain: it reads
    // Bob, and passes nothing over. Nothing changes after that.
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(fingerprint(&laptop, &gid), live);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Live"));
    assert!(texts(&laptop, &gid).contains(&"after the rename".to_string()));
    assert_eq!(notices(&laptop, &gid), 0);
    for device in [&fleet.desktop, &laptop] {
        device.reconcile_tip().await.unwrap();
        let idle = device.publish_multi_device().await.unwrap();
        assert!(idle.groups.is_empty(), "{idle:?}");
    }
    assert_eq!(said(&fleet.desktop, &gid, FORK_KEPT_NOTICE), 1);
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(fingerprint(&fleet.bob, &gid), live);
    all_still_talk(&fleet, &[&fleet.desktop, &laptop], "after").await;
}

#[tokio::test]
async fn a_device_on_the_other_branch_moves_over_on_another_members_word() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let start = epoch(&laptop, &gid);

    // The laptop takes a branch nobody follows.
    let dead = fleet.dead_branch(&fleet.desktop, "Dead", fleet.desktop_cursor(), None);
    fleet.put_in_tip(&dead).await;
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(epoch(&laptop, &gid), start + 1);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Dead"));

    // The desktop's rename is the one that lands; Bob follows it and
    // speaks. The laptop cannot open that, and waits.
    fleet.rename(&fleet.desktop, "Live").await;
    bob_says(&fleet, "on the live branch").await;
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(!texts(&laptop, &gid).contains(&"on the live branch".to_string()));

    // The desktop's document, at the laptop's epoch, is the other branch.
    // Bob's message opens under it alone: the laptop moves over, says so,
    // and reads it.
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(
        fingerprint(&laptop, &gid),
        fingerprint(&fleet.desktop, &gid)
    );
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Live"));
    assert_eq!(said(&laptop, &gid, FORK_ADOPTED_NOTICE), 1);
    assert!(texts(&laptop, &gid).contains(&"on the live branch".to_string()));
    all_still_talk(&fleet, &[&fleet.desktop, &laptop], "after").await;
}

#[tokio::test]
async fn with_nothing_else_to_go_on_every_device_takes_the_earlier_commit() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let tablet = fleet.another_device().await;
    // Two branches from one epoch, with nothing on the stream after them:
    // the one whose commit came earlier, by its cursor, ranks first.
    let at = fleet.desktop_cursor() + 5;
    let earlier = fleet.dead_branch(&fleet.desktop, "Earlier", at, None);
    let later = fleet.dead_branch(&fleet.desktop, "Later", at + 1, None);

    // The laptop takes the later one first, the tablet the earlier one.
    fleet.put_in_tip(&later).await;
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Later"));
    fleet.put_in_tip(&earlier).await;
    tablet.reconcile_tip().await.unwrap();
    assert_eq!(name(&tablet, &gid).as_deref(), Some("Earlier"));

    // Each meets the other's; both end on the earlier.
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Earlier"));
    assert_eq!(said(&laptop, &gid, FORK_ADOPTED_NOTICE), 1);
    fleet.put_in_tip(&later).await;
    tablet.reconcile_tip().await.unwrap();
    assert_eq!(name(&tablet, &gid).as_deref(), Some("Earlier"));
    assert_eq!(said(&tablet, &gid, FORK_KEPT_NOTICE), 1);
    assert_eq!(fingerprint(&laptop, &gid), fingerprint(&tablet, &gid));
}

#[tokio::test]
async fn a_branch_that_parted_further_back_is_not_taken_for_a_step_forward() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let _laptop = fleet.on_fleet_tip().await;
    let base = fleet.listed().await;
    let cursor = fleet.desktop_cursor();
    let record = fleet.desktop.store_group(&gid).unwrap().unwrap();
    let mut group = CordnGroup::restore_snapshot(&record.state_bytes).unwrap();

    // A branch that never landed, two commits long, chained to the
    // document both devices started from.
    let first = fleet.dead_from(&mut group, "Dead one", cursor + 1, Some(base));
    let first_address = fleet.upload(&Document::Group(first)).await;
    let second = fleet.dead_from(&mut group, "Dead two", cursor + 2, Some(first_address));

    // The desktop's rename is the one that lands.
    fleet.rename(&fleet.desktop, "Live").await;
    let live = fingerprint(&fleet.desktop, &gid);
    let at = epoch(&fleet.desktop, &gid);

    // The other branch's document is a later epoch, but it parted from
    // this device's branch at the epoch before: a fork, which this
    // device's landed commit wins.
    fleet.put_in_tip(&second).await;
    fleet.desktop.reconcile_tip().await.unwrap();
    assert_eq!(epoch(&fleet.desktop, &gid), at);
    assert_eq!(fingerprint(&fleet.desktop, &gid), live);
    assert_eq!(said(&fleet.desktop, &gid, FORK_KEPT_NOTICE), 1);
}

#[tokio::test]
async fn another_members_commit_no_device_published_is_no_fork() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    // Bob is made an admin; the laptop takes that from the desktop.
    fleet
        .desktop
        .set_member_admin(&gid, &fleet.bob.pubkey_hex(), true)
        .await
        .unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(epoch(&laptop, &gid), epoch(&fleet.desktop, &gid));

    // Bob renames: an epoch no device of Alice's publishes. Both read it.
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .update_group_metadata(&gid, Some("Bob's"), None)
        .await
        .unwrap();
    for device in [&fleet.desktop, &laptop] {
        device.catch_up_group(&gid).await.unwrap();
    }
    // The desktop renames after it and publishes: its document's chain
    // goes back past Bob's epoch to one both devices held. A step forward.
    fleet.rename(&fleet.desktop, "Desktop's").await;
    fleet.desktop.publish_multi_device().await.unwrap();
    let taken = laptop.reconcile_tip().await.unwrap();
    assert_eq!(taken.advanced, vec![gid.clone()], "{taken:?}");
    assert_eq!(
        fingerprint(&laptop, &gid),
        fingerprint(&fleet.desktop, &gid)
    );
    assert_eq!(said(&laptop, &gid, FORK_ADOPTED_NOTICE), 0);
    assert_eq!(said(&laptop, &gid, FORK_KEPT_NOTICE), 0);
    all_still_talk(&fleet, &[&fleet.desktop, &laptop], "after").await;
}

impl Fleet {
    /// The desktop and the laptop each send twice without reading the
    /// other first, so they use the same key numbers, and neither can read
    /// the other's two (10.1).
    async fn collide(&self, laptop: &Arc<AccountRuntime>) {
        self.collide_run(laptop, 1).await;
    }

    /// Two such runs at one epoch, with the devices reading each other
    /// between them: the trouble came back after it healed.
    async fn collide_twice(&self, laptop: &Arc<AccountRuntime>) {
        self.collide_run(laptop, 1).await;
        self.take_turns(laptop, "between").await;
        self.collide_run(laptop, 2).await;
    }

    /// The desktop and the laptop each send once and read the other's.
    async fn take_turns(&self, laptop: &Arc<AccountRuntime>, tag: &str) {
        let gid = &self.gid;
        let d = format!("desktop {tag}");
        self.desktop.send_text(gid, &d, None).await.unwrap();
        laptop.catch_up_group(gid).await.unwrap();
        assert!(
            texts(laptop, gid).contains(&d),
            "the laptop did not read {d}"
        );
        let l = format!("laptop {tag}");
        laptop.send_text(gid, &l, None).await.unwrap();
        self.desktop.catch_up_group(gid).await.unwrap();
        assert!(
            texts(&self.desktop, gid).contains(&l),
            "the desktop did not read {l}"
        );
    }

    async fn collide_run(&self, laptop: &Arc<AccountRuntime>, run: usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let gid = &self.gid;
        for device in [&self.desktop, laptop] {
            device.catch_up_group(gid).await.unwrap();
        }
        for text in ["desktop one", "desktop two"] {
            self.desktop
                .send_text(gid, &format!("{text}, run {run}"), None)
                .await
                .unwrap();
        }
        self._coordinator.refuse_reads.store(true, Relaxed);
        for text in ["laptop one", "laptop two"] {
            laptop
                .send_text(gid, &format!("{text}, run {run}"), None)
                .await
                .unwrap();
        }
        self._coordinator.refuse_reads.store(false, Relaxed);
        for device in [&self.desktop, laptop] {
            device.catch_up_group(gid).await.unwrap();
            assert_eq!(said(device, gid, SIBLING_SEND_NOTICE), run);
        }
    }

    /// Bob made an admin by the desktop, and the laptop on that state.
    async fn bob_is_admin(&self, laptop: &Arc<AccountRuntime>) {
        self.desktop
            .set_member_admin(&self.gid, &self.bob.pubkey_hex(), true)
            .await
            .unwrap();
        self.desktop.publish_multi_device().await.unwrap();
        laptop.reconcile_tip().await.unwrap();
        assert_eq!(
            fingerprint(laptop, &self.gid),
            fingerprint(&self.desktop, &self.gid)
        );
    }

    /// Bob's timeline, as many rows as it has.
    fn bob_rows(&self) -> usize {
        self.bob.store_messages(&self.gid).unwrap().len()
    }

    /// Every device of Alice's and Bob on one state, and Alice's devices
    /// reading each other again.
    async fn mended(&self, laptop: &Arc<AccountRuntime>, at: u64) {
        let gid = &self.gid;
        self.bob.catch_up_group(gid).await.unwrap();
        let state = fingerprint(&self.desktop, gid);
        assert_eq!(epoch(&self.desktop, gid), at);
        assert_eq!(fingerprint(laptop, gid), state);
        assert_eq!(fingerprint(&self.bob, gid), state);
        let bob_had = self.bob_rows();
        self.desktop
            .send_text(gid, "desktop, mended", None)
            .await
            .unwrap();
        laptop.catch_up_group(gid).await.unwrap();
        assert!(texts(laptop, gid).contains(&"desktop, mended".to_string()));
        laptop.send_text(gid, "laptop, mended", None).await.unwrap();
        self.desktop.catch_up_group(gid).await.unwrap();
        assert!(texts(&self.desktop, gid).contains(&"laptop, mended".to_string()));
        // Bob gets the two messages and no line for the repair.
        self.bob.catch_up_group(gid).await.unwrap();
        assert_eq!(self.bob_rows(), bob_had + 2);
        for device in [&self.desktop, laptop] {
            for notice in [LOST_TO_SIBLING_NOTICE, UNDONE_CHANGE_NOTICE] {
                assert_eq!(said(device, gid, notice), 0, "{notice}");
            }
        }
    }
}

#[tokio::test]
async fn two_devices_that_keep_missing_each_other_are_mended() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    // Alice is not an admin: Bob is, and took it from her. Anyone may
    // update their own keys.
    let alice = fleet.owner.public_key_hex().to_string();
    fleet.bob_is_admin(&laptop).await;
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .set_member_admin(&gid, &alice, false)
        .await
        .unwrap();
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    let before = epoch(&fleet.desktop, &gid);
    assert_eq!(epoch(&laptop, &gid), before);

    fleet.collide_twice(&laptop).await;
    fleet.bob.catch_up_group(&gid).await.unwrap();
    let bob_had = fleet.bob_rows();
    assert_eq!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::Made
    );
    // The laptop takes the state after it from the desktop's document.
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(matches!(
        laptop.repair_divergence(&gid).await.unwrap(),
        Repair::NotNeeded(_)
    ));
    fleet.bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(fleet.bob_rows(), bob_had, "Bob's timeline shows the repair");
    fleet.mended(&laptop, before + 1).await;
    // Nothing more to mend: the next repair is not made.
    assert!(matches!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::NotNeeded(_)
    ));
}

#[tokio::test]
async fn two_devices_mending_at_once_make_one_change() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;

    // The desktop's repair is on its way and the desktop is told it
    // failed; the laptop's reaches the stream just behind it.
    *fleet._coordinator.post_fault.lock().await = PostFault::Held;
    fleet.desktop.repair_divergence(&gid).await.unwrap_err();
    *fleet._coordinator.post_fault.lock().await = PostFault::None;
    assert_eq!(
        laptop.repair_divergence(&gid).await.unwrap(),
        Repair::NotNeeded("another device mended it first")
    );

    // The desktop's is there after all; it takes it and publishes.
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    laptop.catch_up_group(&gid).await.unwrap();
    fleet.mended(&laptop, before + 1).await;
}

#[tokio::test]
async fn a_device_that_sees_the_other_mend_it_first_does_not_mend_it_again() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;
    assert_eq!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::Made
    );
    // The desktop's document is not out yet: the laptop sees its commit on
    // the stream and waits for it.
    assert!(matches!(
        laptop.repair_divergence(&gid).await.unwrap(),
        Repair::Deferred(_)
    ));
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert!(matches!(
        laptop.repair_divergence(&gid).await.unwrap(),
        Repair::NotNeeded(_)
    ));
    laptop.catch_up_group(&gid).await.unwrap();
    fleet.mended(&laptop, before + 1).await;
}

#[tokio::test]
async fn a_repair_waits_for_a_tip_it_can_read() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;
    fleet
        .desktop
        .set_md_relays(vec!["ws://127.0.0.1:9".into()])
        .unwrap();
    assert!(matches!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::Deferred(_)
    ));
    assert_eq!(epoch(&fleet.desktop, &gid), before);
    fleet
        .desktop
        .set_md_relays(vec![fleet.tip_relay.clone()])
        .unwrap();
    assert_eq!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::Made
    );
}

#[tokio::test]
async fn a_commit_after_the_trouble_is_the_repair() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    fleet.bob_is_admin(&laptop).await;
    fleet.collide_twice(&laptop).await;
    // Bob renames: a new epoch, with fresh keys for Alice's place.
    fleet.bob.catch_up_group(&gid).await.unwrap();
    fleet
        .bob
        .update_group_metadata(&gid, Some("Bob's"), None)
        .await
        .unwrap();
    let after = epoch(&fleet.bob, &gid);
    for device in [&fleet.desktop, &laptop] {
        assert!(matches!(
            device.repair_divergence(&gid).await.unwrap(),
            Repair::NotNeeded(_)
        ));
        assert_eq!(epoch(device, &gid), after);
    }
    fleet.mended(&laptop, after).await;
}

#[tokio::test]
async fn no_repair_without_sync() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;
    fleet.desktop.disable_multi_device().unwrap();
    assert!(matches!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::NotNeeded(_)
    ));
    assert_eq!(epoch(&fleet.desktop, &gid), before);
}

#[tokio::test]
async fn a_repair_carries_no_proposal_waiting_in_the_group() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;
    // A proposal to remove Bob waits in the desktop's state.
    let store = CordnStore::open(fleet.dirs[0].path()).unwrap();
    let mut record = store.load_group(&gid).unwrap().unwrap();
    let mut group = CordnGroup::restore_snapshot(&record.state_bytes).unwrap();
    let bob = fleet.bob.pubkey_hex();
    let leaf = group
        .members()
        .into_iter()
        .find(|(_, id)| id.eq_ignore_ascii_case(&bob))
        .unwrap()
        .0;
    group.inner.propose_remove(leaf).unwrap();
    let held = group.snapshot().unwrap();
    record.state_bytes = held.clone().into();
    store.save_group(&record).unwrap();
    assert!(matches!(
        fleet.desktop.repair_divergence(&gid).await.unwrap(),
        Repair::Deferred(_)
    ));
    assert_eq!(epoch(&fleet.desktop, &gid), before);
}

#[tokio::test]
async fn a_repair_that_never_reached_the_coordinator_is_undone_without_a_word() {
    use std::sync::atomic::Ordering::Relaxed;
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide_twice(&laptop).await;
    *fleet._coordinator.post_fault.lock().await = PostFault::Refused;
    fleet._coordinator.blind_after_post.store(true, Relaxed);
    fleet.desktop.repair_divergence(&gid).await.unwrap_err();
    *fleet._coordinator.post_fault.lock().await = PostFault::None;
    fleet._coordinator.refuse_reads.store(false, Relaxed);
    fleet.desktop.catch_up_group(&gid).await.unwrap();
    assert_eq!(epoch(&fleet.desktop, &gid), before);
    assert_eq!(said(&fleet.desktop, &gid, UNDONE_CHANGE_NOTICE), 0);
}

#[tokio::test]
async fn a_following_device_mends_it_by_itself() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    let _desktop = fleet.desktop.start_multi_device_follow();
    let _laptop = laptop.start_multi_device_follow();
    fleet.collide_twice(&laptop).await;
    // After a wait of up to 15 seconds, one of them commits and
    // publishes, and the other takes it in from the tip.
    let mut waited = 0;
    while !(epoch(&fleet.desktop, &gid) > before && epoch(&laptop, &gid) > before) {
        assert!(waited < 400, "no repair within forty seconds");
        tokio::time::sleep(Duration::from_millis(100)).await;
        waited += 1;
    }
    for device in [&fleet.desktop, &laptop] {
        device.catch_up_group(&gid).await.unwrap();
    }
    fleet.mended(&laptop, before + 1).await;
}

#[tokio::test]
async fn one_run_of_lost_messages_heals_by_itself_and_is_not_mended() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let laptop = fleet.on_fleet_tip().await;
    let before = epoch(&fleet.desktop, &gid);
    fleet.collide(&laptop).await;
    // Each read past the other's: they read each other again.
    for round in 0..3 {
        fleet.take_turns(&laptop, &format!("turn {round}")).await;
    }
    for device in [&fleet.desktop, &laptop] {
        assert!(matches!(
            device.repair_divergence(&gid).await.unwrap(),
            Repair::NotNeeded(_)
        ));
        assert_eq!(epoch(device, &gid), before);
    }
}

impl Fleet {
    /// Bob makes a group of his own and invites Alice: the welcome is made
    /// with the last-resort key package the coordinator serves for her.
    async fn bob_invites_alice(&self) -> String {
        let gid = self
            .bob
            .create_group(Some(&self.coordinator_pk), "Bob's own", "", vec![], None)
            .await
            .unwrap()
            .gid;
        self.bob
            .invite_members(&gid, &[self.owner.public_key_hex().to_string()])
            .await
            .unwrap();
        gid
    }

    /// The meta document `device` published last.
    async fn meta_of(&self, device: &AccountRuntime, address: &str) -> MetaDocument {
        match self.document(device, address).await {
            Document::Meta(meta) => meta,
            other => panic!("{other:?}"),
        }
    }
}

/// The last-resort key packages `device` holds.
fn last_resorts(device: &AccountRuntime) -> Vec<String> {
    device
        .store_key_package_infos()
        .unwrap()
        .into_iter()
        .filter(|k| k.is_last_resort)
        .map(|k| k.kp_ref)
        .collect()
}

#[tokio::test]
async fn an_invitation_made_with_another_devices_key_package_opens_here() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let theirs = last_resorts(&fleet.desktop);
    assert_eq!(theirs.len(), 1);

    // A new laptop finds the desktop's package served, and does not hold
    // it. Bob invites Alice with it before the laptop is linked.
    let laptop = fleet.laptop().await;
    laptop
        .add_coordinator(&fleet.coordinator_pk, Some("Fake"), vec![], true)
        .unwrap();
    let found = laptop
        .reconcile_key_packages(&fleet.coordinator_pk)
        .await
        .unwrap();
    assert!(!found.is_here());
    let bobs = fleet.bob_invites_alice().await;
    laptop.poll_inbox().await.unwrap();
    let waiting = laptop.store_pending_welcomes().unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(
        laptop.accept_welcome(&waiting[0]).await.is_err(),
        "the invitation opened without the package"
    );

    // Linked, it takes the package in from the meta document: the
    // invitation opens, and nothing is asked.
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(last_resorts(&laptop), theirs);
    let found = laptop
        .reconcile_key_packages(&fleet.coordinator_pk)
        .await
        .unwrap();
    assert!(found.is_here());
    let view = laptop.key_packages(&fleet.coordinator_pk).await.unwrap();
    assert!(!view.elsewhere, "{view:?}");
    // The invitation is read as soon as the package is in: it shows the
    // group's name before anyone answers it.
    let welcomes = laptop.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1);
    assert_eq!(welcomes[0].group_name.as_deref(), Some("Bob's own"));
    laptop.accept_welcome(&welcomes[0]).await.unwrap();
    fleet
        .bob
        .send_text(&bobs, "hello, laptop", None)
        .await
        .unwrap();
    laptop.catch_up_group(&bobs).await.unwrap();
    assert!(texts(&laptop, &bobs).contains(&"hello, laptop".to_string()));
}

#[tokio::test]
async fn one_key_package_serves_every_coordinator() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let ours = last_resorts(&fleet.desktop);
    let second = FakeCordnServer::start(fleet.relay.clone());
    let second_pk = second.keys.public_key_hex().to_string();

    // A second coordinator gets the same package, and the meta document
    // says it is published on both.
    fleet
        .desktop
        .add_coordinator(&second_pk, Some("Second"), vec![], false)
        .unwrap();
    let there = fleet
        .desktop
        .reconcile_key_packages(&second_pk)
        .await
        .unwrap();
    assert!(there.is_here());
    assert_eq!(last_resorts(&fleet.desktop), ours);
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    let meta = fleet
        .meta_of(&fleet.desktop, sent.meta.as_deref().unwrap())
        .await;
    let mut both = vec![fleet.coordinator_pk.clone(), second_pk.clone()];
    both.sort();
    assert_eq!(
        meta.last_resort_key_package.unwrap().coordinators,
        Some(both)
    );

    // Another device of the account takes it for both.
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    laptop
        .add_coordinator(&second_pk, Some("Second"), vec![], false)
        .unwrap();
    assert!(
        laptop
            .reconcile_key_packages(&second_pk)
            .await
            .unwrap()
            .is_here()
    );
    assert_eq!(last_resorts(&laptop), ours);

    // Removing the second coordinator keeps the package for the first.
    fleet.desktop.remove_coordinator(&second_pk).await.unwrap();
    assert_eq!(last_resorts(&fleet.desktop), ours);
    assert!(
        fleet
            .desktop
            .reconcile_key_packages(&fleet.coordinator_pk)
            .await
            .unwrap()
            .is_here()
    );
}

#[tokio::test]
async fn a_claim_not_yet_sent_outlasts_another_devices_older_word() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let second = FakeCordnServer::start(fleet.relay.clone());
    let second_pk = second.keys.public_key_hex().to_string();

    // The desktop publishes its package on a second coordinator; before
    // that goes out, the laptop sends a meta document of its own, which
    // knows only the first.
    fleet
        .desktop
        .add_coordinator(&second_pk, Some("Second"), vec![], false)
        .unwrap();
    fleet
        .desktop
        .reconcile_key_packages(&second_pk)
        .await
        .unwrap();
    laptop.leave_group(&gid).await.unwrap();
    let laptops = laptop.publish_multi_device().await.unwrap();
    let older = fleet
        .meta_of(&laptop, laptops.meta.as_deref().unwrap())
        .await;
    assert_eq!(
        older.last_resort_key_package.unwrap().coordinators,
        Some(vec![fleet.coordinator_pk.clone()])
    );

    // The desktop reads it, keeps its own word, and sends it.
    fleet.desktop.reconcile_tip().await.unwrap();
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    let meta = fleet
        .meta_of(&fleet.desktop, sent.meta.as_deref().unwrap())
        .await;
    let mut both = vec![fleet.coordinator_pk.clone(), second_pk.clone()];
    both.sort();
    assert_eq!(
        meta.last_resort_key_package.unwrap().coordinators,
        Some(both)
    );
}

#[tokio::test]
async fn a_key_package_that_is_not_the_accounts_is_not_taken_in() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    let before = last_resorts(&fleet.desktop);
    let b64 =
        |bytes: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
    let bobs =
        hushroom_cordn::mls::codecs::generate_cordn_key_package(&fleet.bob.pubkey_hex(), true)
            .unwrap();
    let one_use = hushroom_cordn::mls::codecs::generate_cordn_key_package(
        fleet.owner.public_key_hex(),
        false,
    )
    .unwrap();
    let other =
        hushroom_cordn::mls::codecs::generate_cordn_key_package(fleet.owner.public_key_hex(), true)
            .unwrap();
    let another =
        hushroom_cordn::mls::codecs::generate_cordn_key_package(fleet.owner.public_key_hex(), true)
            .unwrap();
    for entry in [
        // Bob's.
        LastResortKeyPackageEntry {
            key_package: b64(&bobs.kp_bytes),
            private_key_package: b64(&bobs.bundle_bytes),
            coordinators: Some(vec![fleet.coordinator_pk.clone()]),
        },
        // Not a last-resort one.
        LastResortKeyPackageEntry {
            key_package: b64(&one_use.kp_bytes),
            private_key_package: b64(&one_use.bundle_bytes),
            coordinators: Some(vec![fleet.coordinator_pk.clone()]),
        },
        // With another package's private half.
        LastResortKeyPackageEntry {
            key_package: b64(&other.kp_bytes),
            private_key_package: b64(&another.bundle_bytes),
            coordinators: Some(vec![fleet.coordinator_pk.clone()]),
        },
    ] {
        fleet.put_meta(&fleet.desktop, entry).await;
        fleet.desktop.reconcile_tip().await.unwrap();
        assert_eq!(last_resorts(&fleet.desktop), before);
    }
}

impl Fleet {
    /// A meta document carrying `entry` put in the tip `device` follows, as
    /// another app of the account would.
    async fn put_meta(&self, device: &AccountRuntime, entry: LastResortKeyPackageEntry) {
        let mut contents = self.tip_now(device).await;
        let cfg = device.md_config().unwrap();
        let dek = DekSeal::from_secret_hex(&cfg.dek_hex).unwrap();
        let meta = MetaDocument {
            last_resort_key_package: Some(entry),
            ..MetaDocument::new(Vec::new(), now_ms())
        };
        let sealed = dek.seal(&Document::Meta(meta).to_json()).unwrap();
        BlossomClient::new()
            .unwrap()
            .upload(&self.media, sealed.as_bytes(), None)
            .await
            .unwrap();
        contents.meta = Some(document_address(&sealed));
        let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
        let (found, _) = RelayPool::new(None)
            .query_replaceable_with_answered(
                std::slice::from_ref(&self.tip_relay),
                eph.public_key_hex(),
                TIP_OUTER_KIND,
                &cfg.d_tag,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let at = found.expect("a tip").created_at + 1;
        let tip = Tip::build(&self.owner, &eph, &cfg.d_tag, &contents, at).unwrap();
        RelayPool::new(None)
            .publish(
                std::slice::from_ref(&self.tip_relay),
                tip,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// Two devices that each published a package of their own on one
/// coordinator before they were linked, as before packages were shared:
/// the coordinator serves the laptop's, and the desktop still has its own
/// noted there. Linked, both settle on the one served, with nothing asked.
#[tokio::test]
async fn two_devices_that_each_made_a_package_settle_on_the_one_served() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let desktops = last_resorts(&fleet.desktop);
    let dir = tempfile::tempdir().unwrap();
    CordnStore::open(dir.path())
        .unwrap()
        .set_blossom_servers(std::slice::from_ref(&fleet.media))
        .unwrap();
    let laptop = AccountRuntime::login_secret(
        dir.path(),
        &fleet.owner.secret_hex(),
        TransportOverride::Fixed(fleet.relay.clone()),
    )
    .unwrap();
    laptop
        .add_coordinator(&fleet.coordinator_pk, Some("Fake"), vec![], true)
        .unwrap();
    let laptops = laptop
        .take_over_last_resort(&fleet.coordinator_pk)
        .await
        .unwrap()
        .kp_ref
        .clone();
    assert!(!desktops.contains(&laptops));
    // As a store from before claims has it: the claim is not waiting to go
    // out, it was made when the store was opened.
    let store = CordnStore::open(dir.path()).unwrap();
    store
        .note_md_claims_sent(store.md_claims_changes().unwrap())
        .unwrap();
    drop(store);
    fleet.dirs.push(dir);

    // The desktop, first, finds a package served it does not hold, as it
    // did before; once the laptop has said the package is its, it holds it.
    laptop.pair_multi_device(&code).await.unwrap();
    for _ in 0..2 {
        for device in [&fleet.desktop, &laptop] {
            device.reconcile_tip().await.unwrap();
            device
                .reconcile_key_packages(&fleet.coordinator_pk)
                .await
                .unwrap();
            device.publish_multi_device().await.unwrap();
        }
    }
    for device in [&fleet.desktop, &laptop] {
        assert!(
            device
                .reconcile_key_packages(&fleet.coordinator_pk)
                .await
                .unwrap()
                .is_here()
        );
        assert!(last_resorts(device).contains(&laptops));
        let view = device.key_packages(&fleet.coordinator_pk).await.unwrap();
        assert!(!view.elsewhere, "{view:?}");
    }
    let tip = fleet.tip_now(&laptop).await;
    let meta = fleet.meta_of(&laptop, tip.meta.as_deref().unwrap()).await;
    let entry = meta.last_resort_key_package.unwrap();
    let made = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        &entry.key_package,
    )
    .unwrap();
    assert_eq!(
        hushroom_cordn::mls::codecs::inspect_key_package(&made)
            .unwrap()
            .kp_ref_hex,
        laptops
    );
    assert_eq!(entry.coordinators, Some(vec![fleet.coordinator_pk.clone()]));
    // Settled: another round changes nothing.
    let before = fleet.tip_now(&laptop).await.meta;
    for device in [&fleet.desktop, &laptop] {
        device.reconcile_tip().await.unwrap();
        device
            .reconcile_key_packages(&fleet.coordinator_pk)
            .await
            .unwrap();
        device.publish_multi_device().await.unwrap();
    }
    assert_eq!(fleet.tip_now(&laptop).await.meta, before);
}

#[tokio::test]
async fn taking_the_package_off_one_coordinator_reaches_the_other_device() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let ours = last_resorts(&fleet.desktop).remove(0);
    let second = FakeCordnServer::start(fleet.relay.clone());
    let second_pk = second.keys.public_key_hex().to_string();
    fleet
        .desktop
        .add_coordinator(&second_pk, Some("Second"), vec![], false)
        .unwrap();
    fleet
        .desktop
        .reconcile_key_packages(&second_pk)
        .await
        .unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let mut both = vec![fleet.coordinator_pk.clone(), second_pk.clone()];
    both.sort();
    assert_eq!(laptop.store_key_package_claims(&ours).unwrap(), both);

    // Taken off the second, it stays on the first, and the laptop hears so.
    fleet
        .desktop
        .remove_key_package(&second_pk, &ours)
        .await
        .unwrap();
    assert_eq!(last_resorts(&fleet.desktop), std::slice::from_ref(&ours));
    let sent = fleet.desktop.publish_multi_device().await.unwrap();
    let meta = fleet
        .meta_of(&fleet.desktop, sent.meta.as_deref().unwrap())
        .await;
    assert_eq!(
        meta.last_resort_key_package.unwrap().coordinators,
        Some(vec![fleet.coordinator_pk.clone()])
    );
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(
        laptop.store_key_package_claims(&ours).unwrap(),
        [fleet.coordinator_pk.clone()]
    );
}

/// Signing out of one linked device leaves the account's package where it
/// is: the other devices open invitations made with it.
#[tokio::test]
async fn signing_out_of_one_linked_device_leaves_the_accounts_package() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop
        .add_coordinator(&fleet.coordinator_pk, Some("Fake"), vec![], true)
        .unwrap();
    laptop.pair_multi_device(&code).await.unwrap();
    assert!(
        laptop
            .reconcile_key_packages(&fleet.coordinator_pk)
            .await
            .unwrap()
            .is_here()
    );
    // A one-use package of the laptop's goes; the shared one stays.
    laptop
        .publish_key_package(&fleet.coordinator_pk, false)
        .await
        .unwrap();
    assert_eq!(laptop.withdraw_key_packages().await, 1);

    let bobs = fleet.bob_invites_alice().await;
    fleet.desktop.poll_inbox().await.unwrap();
    let welcome = fleet
        .desktop
        .store_pending_welcomes()
        .unwrap()
        .into_iter()
        .find(|w| w.group_name.as_deref() == Some("Bob's own"))
        .expect("the invitation reached the desktop");
    fleet.desktop.accept_welcome(&welcome).await.unwrap();
    assert!(fleet.desktop.store_group(&bobs).unwrap().is_some());
}

/// Taking off a one-use package is not news for the other devices: this
/// device goes on taking in where theirs is published.
#[tokio::test]
async fn removing_a_one_use_package_does_not_stop_taking_in_the_others_word() {
    let mut fleet = fleet().await;
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let ours = last_resorts(&fleet.desktop).remove(0);
    let laptop = fleet.laptop().await;
    laptop
        .add_coordinator(&fleet.coordinator_pk, Some("Fake"), vec![], true)
        .unwrap();
    laptop.pair_multi_device(&code).await.unwrap();
    let one_use = laptop
        .publish_key_package(&fleet.coordinator_pk, false)
        .await
        .unwrap()
        .kp_ref
        .clone();
    laptop
        .remove_key_package(&fleet.coordinator_pk, &one_use)
        .await
        .unwrap();
    laptop.publish_multi_device().await.unwrap();

    // The desktop publishes the package on a second coordinator; the
    // laptop takes that in.
    let second = FakeCordnServer::start(fleet.relay.clone());
    let second_pk = second.keys.public_key_hex().to_string();
    fleet
        .desktop
        .add_coordinator(&second_pk, Some("Second"), vec![], false)
        .unwrap();
    fleet
        .desktop
        .reconcile_key_packages(&second_pk)
        .await
        .unwrap();
    fleet.desktop.publish_multi_device().await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    let mut both = vec![fleet.coordinator_pk.clone(), second_pk];
    both.sort();
    assert_eq!(laptop.store_key_package_claims(&ours).unwrap(), both);
}

impl Fleet {
    /// Whether the media server still has `address`.
    async fn on_server(&self, address: &str) -> bool {
        BlossomClient::new()
            .unwrap()
            .fetch(&format!("{}/{address}", self.media))
            .await
            .is_ok()
    }

    /// Publishes `contents` as the tip `device` follows, after whatever is
    /// there, as another app of the account would.
    async fn relist(&self, device: &AccountRuntime, contents: &TipContents) {
        let cfg = device.md_config().unwrap();
        let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
        let (found, _) = RelayPool::new(None)
            .query_replaceable_with_answered(
                std::slice::from_ref(&self.tip_relay),
                eph.public_key_hex(),
                TIP_OUTER_KIND,
                &cfg.d_tag,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let at = found.expect("a tip").created_at + 1;
        let tip = Tip::build(&self.owner, &eph, &cfg.d_tag, contents, at).unwrap();
        RelayPool::new(None)
            .publish(
                std::slice::from_ref(&self.tip_relay),
                tip,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
    }

    /// The desktop leaves a group of its own making: the meta document
    /// changes. Gives the tip's meta document after.
    async fn new_meta(&self, name: &str) -> String {
        let gid = self
            .desktop
            .create_group(Some(&self.coordinator_pk), name, "", vec![], None)
            .await
            .unwrap()
            .gid;
        self.desktop.publish_multi_device().await.unwrap();
        self.desktop.leave_group(&gid).await.unwrap();
        self.desktop.publish_multi_device().await.unwrap();
        self.tip_now(&self.desktop).await.meta.unwrap()
    }
}

#[tokio::test]
async fn an_old_meta_document_is_deleted_a_while_after_the_tip_moves_past_it() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    // Turning sync on sends one already, with the account's key package.
    let at_start = fleet.tip_now(&fleet.desktop).await.meta;
    let first = fleet.new_meta("One").await;
    let second = fleet.new_meta("Two").await;
    assert_ne!(first, second);

    // Just replaced: kept, for a device that read the tip before.
    let now = now_ms();
    let done = fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    assert!(done.deleted.is_empty(), "{done:?}");
    assert!(fleet.on_server(&first).await);
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    let mut gone = done.deleted.clone();
    gone.sort();
    let mut want: Vec<String> = at_start.into_iter().chain([first.clone()]).collect();
    want.sort();
    assert_eq!(gone, want);
    assert!(!fleet.on_server(&first).await);
    assert!(fleet.on_server(&second).await);
    // Deleted once: nothing is left to do.
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + 2 * CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert!(
        done.deleted.is_empty() && done.failed.is_empty(),
        "{done:?}"
    );
}

#[tokio::test]
async fn nothing_the_tip_lists_is_deleted() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    let first = fleet.new_meta("One").await;
    fleet.new_meta("Two").await;
    let now = now_ms();
    fleet.desktop.clean_up_documents_as_of(now).await.unwrap();

    // Another app of the account lists the first meta document again; the
    // desktop has not read that tip.
    let mut contents = fleet.tip_now(&fleet.desktop).await;
    contents.meta = Some(first.clone());
    fleet.relist(&fleet.desktop, &contents).await;
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    // The one sent when sync was turned on may go; the one listed stays.
    assert!(!done.deleted.contains(&first), "{done:?}");
    assert!(fleet.on_server(&first).await);
}

#[tokio::test]
async fn nothing_is_deleted_with_sync_off() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    let first = fleet.new_meta("One").await;
    fleet.new_meta("Two").await;
    let now = now_ms();
    fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    fleet.desktop.disable_multi_device().unwrap();
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert!(done.deleted.is_empty(), "{done:?}");
    assert!(fleet.on_server(&first).await);
}

/// Group documents far enough behind the tip go and the rest stay. The
/// real window is `KEEP_EPOCHS`; a small one stands in for it here, as a
/// thousand commits would make the test slow.
#[tokio::test]
async fn a_groups_documents_far_behind_the_tip_are_deleted_and_the_rest_kept() {
    const KEEP: u64 = 2;
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let mut sent = vec![
        fleet.tip_now(&fleet.desktop).await.groups[0]
            .address
            .clone(),
    ];
    for n in 0..=KEEP + 1 {
        fleet
            .desktop
            .update_group_metadata(&gid, Some(&format!("Name {n}")), None)
            .await
            .unwrap();
        fleet.desktop.publish_multi_device().await.unwrap();
        sent.push(
            fleet.tip_now(&fleet.desktop).await.groups[0]
                .address
                .clone(),
        );
    }
    // With the real window, a few epochs behind is nowhere near far enough.
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now_ms())
        .await
        .unwrap();
    assert!(done.deleted.is_empty(), "{done:?}");
    for address in &sent {
        assert!(fleet.on_server(address).await);
    }

    // One document an epoch: the last KEEP stay, the three before them go.
    let done = fleet
        .desktop
        .clean_up_documents_keeping(now_ms(), KEEP)
        .await
        .unwrap();
    let mut gone = done.deleted.clone();
    gone.sort();
    let mut want = sent[..3].to_vec();
    want.sort();
    assert_eq!(gone, want);
    for (i, address) in sent.iter().enumerate() {
        assert_eq!(fleet.on_server(address).await, i >= 3, "document {i}");
    }

    // A device linked now still takes the group in.
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(
        name(&laptop, &gid).as_deref(),
        Some(format!("Name {}", KEEP + 1).as_str())
    );
}

/// A document whose publish started again went out with no tip: it is
/// deleted once the minutes a device could be fetching it are past.
#[tokio::test]
async fn a_document_no_tip_listed_is_deleted_after_a_while() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    let cfg = fleet.desktop.md_config().unwrap();
    let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
    let left = BlossomClient::new()
        .unwrap()
        .upload_signed_by(
            &fleet.media,
            b"a document of a publish that started again",
            &eph,
        )
        .await
        .unwrap()
        .sha256_hex;
    let now = now_ms();
    {
        let store = CordnStore::open(fleet.dirs[0].path()).unwrap();
        let mut uploads = store.load_md_uploads().unwrap();
        uploads.push(hushroom_cordn::store::StoredUpload {
            address: left.clone(),
            server: fleet.media.clone(),
            gid: fleet.gid.clone(),
            epoch: 1,
            uploader: eph.public_key_hex().to_string(),
            uploaded_ms: now,
            ..Default::default()
        });
        store.save_md_uploads(&uploads).unwrap();
    }
    let done = fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    assert!(done.deleted.is_empty(), "{done:?}");
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert_eq!(done.deleted, std::slice::from_ref(&left));
    assert!(!fleet.on_server(&left).await);
}

/// A device away while documents of its group were deleted walks back as
/// far as the chain goes and takes the tip's document: it goes on, and
/// nothing holds its publishing back (Cordn multi-device 8.5, 12).
#[tokio::test]
async fn a_device_whose_chain_has_a_deleted_link_catches_up_from_the_tip() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    let start = epoch(&laptop, &gid);

    let mut sent = Vec::new();
    for name in ["One", "Two", "Three"] {
        fleet.rename(&fleet.desktop, name).await;
        bob_says(&fleet, &format!("in {name}")).await;
        fleet.desktop.catch_up_group(&gid).await.unwrap();
        fleet.desktop.publish_multi_device().await.unwrap();
        sent.push(
            fleet.tip_now(&fleet.desktop).await.groups[0]
                .address
                .clone(),
        );
    }
    // The document between gone from the server.
    let cfg = fleet.desktop.md_config().unwrap();
    let eph = NostrKeys::parse_secret(&cfg.eph_hex).unwrap();
    BlossomClient::new()
        .unwrap()
        .delete_signed_by(&fleet.media, &sent[1], &eph)
        .await
        .unwrap();
    assert!(!fleet.on_server(&sent[1]).await);
    bob_says(&fleet, "after the third").await;

    let read = laptop.reconcile_tip().await.unwrap();
    assert!(read.found);
    assert!(read.unresolved.is_empty(), "{read:?}");
    assert_eq!(epoch(&laptop, &gid), start + 3);
    laptop.catch_up_group(&gid).await.unwrap();
    assert!(texts(&laptop, &gid).contains(&"after the third".to_string()));
    assert!(
        CordnStore::open(fleet.dirs.last().unwrap().path())
            .unwrap()
            .load_md_hold(&gid)
            .unwrap()
            .is_none(),
        "the group is held"
    );
    laptop
        .update_group_metadata(&gid, Some("From the laptop"), None)
        .await
        .unwrap();
    let published = laptop.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_none(), "{published:?}");
    assert_eq!(published.groups.len(), 1);
}

/// A tip a relay kept without answering in time still names its documents:
/// they are not taken for leftovers of a publish that stopped, and are
/// kept as long as any group document is.
#[tokio::test]
async fn documents_of_a_tip_no_relay_answered_for_are_kept() {
    let fleet = fleet().await;
    fleet.turn_on_sync(&fleet.desktop).await;
    fleet.tip_quiet.store(true, Ordering::SeqCst);
    fleet.rename(&fleet.desktop, "Quiet").await;
    let published = fleet.desktop.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_some(), "{published:?}");
    fleet.tip_quiet.store(false, Ordering::SeqCst);
    // The relay kept the tip all the same.
    let quiet = fleet.tip_now(&fleet.desktop).await.groups[0]
        .address
        .clone();

    // The device reads its own document back, and the group moves on.
    fleet.rename(&fleet.desktop, "Loud").await;
    let published = fleet.desktop.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_none(), "{published:?}");
    assert_ne!(fleet.tip_now(&fleet.desktop).await.groups[0].address, quiet);
    let now = now_ms();
    fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert!(!done.deleted.contains(&quiet), "{done:?}");
    assert!(fleet.on_server(&quiet).await);
}

impl Fleet {
    /// What the tip at `code`'s address lists, if one is there.
    async fn tip_at(&self, code: &str) -> Option<(i64, TipContents)> {
        let payload = decode_connection_string(code).unwrap();
        let (found, _) = RelayPool::new(None)
            .query_replaceable_with_answered(
                std::slice::from_ref(&self.tip_relay),
                &payload.naddr.pubkey_hex,
                TIP_OUTER_KIND,
                &payload.naddr.identifier,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let found = found?;
        let signer =
            AccountSigner::from(NostrKeys::parse_secret(&self.owner.secret_hex()).unwrap());
        let contents = Tip::open_with_signer(&found, &signer).await?;
        Some((found.created_at, contents))
    }

    /// `device` makes a group and leaves it, so the account's meta
    /// document changes, and publishes; gives the meta document's address.
    async fn tombstone_on(&self, device: &AccountRuntime, name: &str) -> String {
        let gid = device
            .create_group(Some(&self.coordinator_pk), name, "", vec![], None)
            .await
            .unwrap()
            .gid;
        device.publish_multi_device().await.unwrap();
        device.leave_group(&gid).await.unwrap();
        let published = device.publish_multi_device().await.unwrap();
        assert!(published.deferred.is_none(), "{published:?}");
        published.meta.expect("a meta document")
    }
}

/// A new pairing code moves the tip to a new address under a new key with
/// the same documents; the old tip is left as it was.
#[tokio::test]
async fn a_new_pairing_code_moves_the_tip_and_leaves_the_old_one() {
    let fleet = fleet().await;
    let gid = fleet.gid.clone();
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let old_meta = fleet.tombstone_on(&fleet.desktop, "Left").await;
    let (old_at, before) = fleet.tip_at(&old_code).await.unwrap();

    let code = fleet.desktop.rotate_pairing_code().await.unwrap();
    let (old, new) = (
        decode_connection_string(&old_code).unwrap(),
        decode_connection_string(&code).unwrap(),
    );
    assert_ne!(old.naddr.pubkey_hex, new.naddr.pubkey_hex);
    assert_ne!(old.naddr.identifier, new.naddr.identifier);
    assert_eq!(
        fleet
            .desktop
            .md_config()
            .unwrap()
            .connection_string
            .as_deref(),
        Some(code.as_str())
    );

    // The same groups, document key and servers; each document sent again
    // under the new key, saying the same, a group's after the one it
    // stands in for.
    let (_, after) = fleet.tip_at(&code).await.expect("the new tip");
    let gids = |t: &TipContents| t.groups.iter().map(|e| e.gid.clone()).collect::<Vec<_>>();
    assert_eq!(gids(&after), gids(&before));
    for (was, is) in before.groups.iter().zip(&after.groups) {
        assert_ne!(was.address, is.address);
        let (Document::Group(was_doc), Document::Group(is_doc)) = (
            fleet.document(&fleet.desktop, &was.address).await,
            fleet.document(&fleet.desktop, &is.address).await,
        ) else {
            panic!("not group documents");
        };
        assert_eq!(is_doc.prev.as_deref(), Some(was.address.as_str()));
        assert_eq!(is_doc.client_state, was_doc.client_state);
        assert_eq!(is_doc.cursor, was_doc.cursor);
    }
    assert_eq!(after.dek_private_key_hex, before.dek_private_key_hex);
    assert_eq!(after.servers, before.servers);
    let new_meta = after.meta.clone().unwrap();
    assert_ne!(new_meta, old_meta);
    let (Document::Meta(was), Document::Meta(is)) = (
        fleet.document(&fleet.desktop, &old_meta).await,
        fleet.document(&fleet.desktop, &new_meta).await,
    ) else {
        panic!("not meta documents");
    };
    assert_eq!(is.removed, was.removed);
    assert!(fleet.signers.lock().unwrap().last() == Some(&new.naddr.pubkey_hex));

    // What the desktop does next goes to the new tip only.
    fleet.rename(&fleet.desktop, "Moved").await;
    fleet.desktop.publish_multi_device().await.unwrap();
    let (_, moved) = fleet.tip_at(&code).await.unwrap();
    assert_ne!(moved.groups, after.groups);
    let (still_at, still) = fleet.tip_at(&old_code).await.unwrap();
    assert_eq!((still_at, still), (old_at, before));

    // A device paired with the new code gets the group as it is now.
    let mut fleet = fleet;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Moved"));
}

#[tokio::test]
async fn no_new_pairing_code_with_sync_off() {
    let fleet = fleet().await;
    assert!(fleet.desktop.rotate_pairing_code().await.is_err());
    fleet.turn_on_sync(&fleet.desktop).await;
    fleet.desktop.disable_multi_device().unwrap();
    assert!(fleet.desktop.rotate_pairing_code().await.is_err());
}

/// A device still on the old code finds, once the other device moves a
/// group on and its state never comes, that sync has stopped; given the new
/// code, it catches up, and what it did in between reaches the other.
#[tokio::test]
async fn a_device_left_on_the_old_code_finds_sync_stopped_and_rejoins() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();

    // The desktop renames; Bob speaks in the new epoch. The laptop cannot
    // take the desktop's commit, and its document never comes.
    fleet.rename(&fleet.desktop, "Moved").await;
    fleet.desktop.publish_multi_device().await.unwrap();
    bob_says(&fleet, "in the new epoch").await;
    laptop.catch_up_group(&gid).await.unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert_eq!(laptop.md_sync_stopped().unwrap(), None, "too soon");

    // Past the wait for another device's document, it gives up and says so.
    laptop.age_md_hold(&gid, 121_000).unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert!(laptop.md_sync_stopped().unwrap().is_some());
    assert_eq!(fleet.desktop.md_sync_stopped().unwrap(), None);

    // In between, the laptop starts a group of its own.
    let made = laptop
        .create_group(Some(&fleet.coordinator_pk), "Laptop's", "", vec![], None)
        .await
        .unwrap()
        .gid;
    laptop.publish_multi_device().await.unwrap();

    // Given the new code, it catches up and its group goes out.
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(laptop.md_sync_stopped().unwrap(), None);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Moved"));
    let published = laptop.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_none(), "{published:?}");
    fleet.desktop.reconcile_tip().await.unwrap();
    assert_eq!(name(&fleet.desktop, &made).as_deref(), Some("Laptop's"));
}

#[tokio::test]
async fn sync_found_stopped_can_be_dismissed() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    fleet.desktop.rotate_pairing_code().await.unwrap();
    fleet.rename(&fleet.desktop, "Moved").await;
    bob_says(&fleet, "in the new epoch").await;
    laptop.catch_up_group(&gid).await.unwrap();
    laptop.age_md_hold(&gid, 121_000).unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert!(laptop.md_sync_stopped().unwrap().is_some());
    laptop.dismiss_md_sync_stopped().unwrap();
    assert_eq!(laptop.md_sync_stopped().unwrap(), None);
}

/// What a device uploaded under the code it replaced is still deleted once
/// nothing needs it, with the key it was uploaded with; what the old tip
/// lists is not, while it lists it.
#[tokio::test]
async fn a_document_sent_under_a_replaced_code_is_still_deleted() {
    let mut fleet = fleet().await;
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    // Turning sync on sends one already, with the account's key package.
    let at_start = fleet.tip_now(&fleet.desktop).await.meta;
    let old_meta = fleet.tombstone_on(&fleet.desktop, "Left").await;
    let old_key = NostrKeys::parse_secret(&fleet.desktop.md_config().unwrap().eph_hex).unwrap();
    fleet.desktop.rotate_pairing_code().await.unwrap();
    assert_eq!(fleet.desktop.md_config().unwrap().retired.len(), 1);

    // The old tip lists it still: it stays.
    let now = now_ms();
    fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert_eq!(done.deleted, at_start.into_iter().collect::<Vec<_>>());
    assert!(fleet.on_server(&old_meta).await);

    // The laptop, on the old code, moves the old tip on.
    fleet.tombstone_on(&laptop, "Gone").await;
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + 2 * CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert_eq!(done.deleted, vec![old_meta.clone()]);
    assert!(!fleet.on_server(&old_meta).await);
    // The group's document, sent under the old key and listed still by the
    // old tip, stays, and so does the key it needs.
    let (_, old_tip) = fleet.tip_at(&old_code).await.unwrap();
    assert!(fleet.on_server(&old_tip.groups[0].address).await);
    let retired = fleet.desktop.md_config().unwrap().retired;
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].eph_hex, old_key.secret_hex());
}

/// A device still on the old code that changes the meta document deletes
/// its old one a while after; the new tip does not list that one, so the
/// device with the new code goes on reading its tip.
#[tokio::test]
async fn a_device_on_the_old_code_deletes_nothing_the_new_tip_needs() {
    let mut fleet = fleet().await;
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    let first = fleet.tombstone_on(&laptop, "One").await;
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();

    // The laptop, on the old tip, changes the meta document again and
    // deletes the one before.
    fleet.tombstone_on(&laptop, "Two").await;
    let now = now_ms();
    laptop.clean_up_documents_as_of(now).await.unwrap();
    let done = laptop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert!(done.deleted.contains(&first), "{done:?}");

    let read = fleet.desktop.reconcile_tip().await.unwrap();
    assert!(read.unresolved.is_empty(), "{read:?}");
    let published = fleet.desktop.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_none(), "{published:?}");
    // A device paired with the new code now reads all the new tip lists.
    let tablet = fleet.laptop().await;
    tablet.pair_multi_device(&code).await.unwrap();
    let read = tablet.reconcile_tip().await.unwrap();
    assert!(read.unresolved.is_empty(), "{read:?}");
    let published = tablet.publish_multi_device().await.unwrap();
    assert!(published.deferred.is_none(), "{published:?}");
}

/// A device given another's new code keeps the key of the code it had, to
/// delete what it uploaded with it once nothing needs it.
#[tokio::test]
async fn a_device_given_a_new_code_deletes_what_it_sent_under_the_old() {
    let mut fleet = fleet().await;
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    let laptops = fleet.tombstone_on(&laptop, "Left").await;
    // One the old tip lists, which stays.
    let listed = fleet.tombstone_on(&laptop, "Also").await;
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(laptop.md_config().unwrap().retired.len(), 1);
    // Pairing again with the same code retires nothing.
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(laptop.md_config().unwrap().retired.len(), 1);

    let now = now_ms();
    laptop.clean_up_documents_as_of(now).await.unwrap();
    let done = laptop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    assert!(done.deleted.contains(&laptops), "{done:?}");
    assert!(!fleet.on_server(&laptops).await);
    assert!(fleet.on_server(&listed).await);
}

/// Sync taken for stopped, because another device's document came after
/// the wait for it, is no longer once the document comes.
#[tokio::test]
async fn sync_found_stopped_goes_when_the_late_document_comes() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&code).await.unwrap();

    // The desktop renames and is gone before it publishes.
    fleet.rename(&fleet.desktop, "Moved").await;
    bob_says(&fleet, "in the new epoch").await;
    laptop.catch_up_group(&gid).await.unwrap();
    laptop.age_md_hold(&gid, 121_000).unwrap();
    laptop.reconcile_tip().await.unwrap();
    assert!(laptop.md_sync_stopped().unwrap().is_some());

    // It comes back and publishes; the laptop takes it in.
    fleet.desktop.publish_multi_device().await.unwrap();
    let read = laptop.reconcile_tip().await.unwrap();
    assert_eq!(read.advanced, vec![gid.clone()]);
    assert_eq!(laptop.md_sync_stopped().unwrap(), None);
    assert_eq!(name(&laptop, &gid).as_deref(), Some("Moved"));
}

/// Sync found stopped is shown over the chat once a stop: noted shown, it
/// is not again, while Settings goes on saying it; once it goes, a stop
/// found later is shown again.
#[tokio::test]
async fn sync_found_stopped_is_shown_once_a_stop() {
    let mut fleet = fleet().await;
    let gid = fleet.gid.clone();
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let laptop = fleet.laptop().await;
    laptop.pair_multi_device(&old_code).await.unwrap();
    assert_eq!(
        laptop.md_sync_stopped_unshown_as_of(i64::MAX).unwrap(),
        None
    );
    // Nothing to note shown yet.
    laptop.note_md_sync_stopped_shown().unwrap();

    let stop = async |n: &str| {
        fleet.rename(&fleet.desktop, n).await;
        fleet.desktop.publish_multi_device().await.unwrap();
        bob_says(&fleet, n).await;
        laptop.catch_up_group(&gid).await.unwrap();
        laptop.age_md_hold(&gid, 121_000).unwrap();
        laptop.reconcile_tip().await.unwrap();
        laptop.md_sync_stopped().unwrap().expect("sync stopped")
    };
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();
    let first = stop("first").await;
    // Not before the wait: a device shut before its tip went out looks the
    // same for a while.
    let later = first + SYNC_STOPPED_SHOW_AFTER_MS;
    assert_eq!(
        laptop.md_sync_stopped_unshown_as_of(later - 1).unwrap(),
        None
    );
    assert_eq!(
        laptop.md_sync_stopped_unshown_as_of(later).unwrap(),
        Some(first)
    );
    laptop.note_md_sync_stopped_shown().unwrap();
    assert_eq!(laptop.md_sync_stopped_unshown_as_of(later).unwrap(), None);
    assert_eq!(laptop.md_sync_stopped().unwrap(), Some(first));

    // Paired with the new code, then left behind by another.
    laptop.pair_multi_device(&code).await.unwrap();
    assert_eq!(laptop.md_sync_stopped().unwrap(), None);
    fleet.desktop.rotate_pairing_code().await.unwrap();
    let second = stop("second").await;
    assert_eq!(
        laptop
            .md_sync_stopped_unshown_as_of(second + SYNC_STOPPED_SHOW_AFTER_MS)
            .unwrap(),
        Some(second)
    );
}

/// Whoever has the old code can delete what its key uploaded, but nothing
/// the new tip lists: each is sent again under the new key.
#[tokio::test]
async fn the_old_code_cannot_delete_what_the_new_tip_lists() {
    let mut fleet = fleet().await;
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    fleet.tombstone_on(&fleet.desktop, "Left").await;
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();
    let old_key = NostrKeys::parse_secret(
        &decode_connection_string(&old_code)
            .unwrap()
            .ephemeral_private_key_hex,
    )
    .unwrap();
    let (_, tip) = fleet.tip_at(&code).await.unwrap();
    assert!(!tip.groups.is_empty());
    let blossom = BlossomClient::new().unwrap();
    for address in tip
        .groups
        .iter()
        .map(|e| &e.address)
        .chain(tip.meta.as_ref())
    {
        assert!(
            blossom
                .delete_signed_by(&fleet.media, address, &old_key)
                .await
                .is_err(),
            "{address} went with the old key"
        );
        assert!(fleet.on_server(address).await);
    }
    // A device paired with the new code reads it all.
    let tablet = fleet.laptop().await;
    tablet.pair_multi_device(&code).await.unwrap();
    let read = tablet.reconcile_tip().await.unwrap();
    assert!(read.unresolved.is_empty(), "{read:?}");
    assert_eq!(
        name(&tablet, &fleet.gid).as_deref(),
        name(&fleet.desktop, &fleet.gid).as_deref()
    );
}

/// A device given back an older code than the one it made deletes nothing
/// the newer tip lists, which the other devices may be on.
#[tokio::test]
async fn an_older_code_given_again_deletes_nothing_the_newer_tip_lists() {
    let mut fleet = fleet().await;
    let old_code = fleet.turn_on_sync(&fleet.desktop).await;
    let code = fleet.desktop.rotate_pairing_code().await.unwrap();
    let (_, newer) = fleet.tip_at(&code).await.unwrap();
    fleet.desktop.pair_multi_device(&old_code).await.unwrap();

    let now = now_ms();
    fleet.desktop.clean_up_documents_as_of(now).await.unwrap();
    let done = fleet
        .desktop
        .clean_up_documents_as_of(now + CLEANUP_GRACE_MS)
        .await
        .unwrap();
    for address in newer
        .groups
        .iter()
        .map(|e| &e.address)
        .chain(newer.meta.as_ref())
    {
        assert!(!done.deleted.contains(address), "{done:?}");
        assert!(fleet.on_server(address).await);
    }
    let tablet = fleet.laptop().await;
    tablet.pair_multi_device(&code).await.unwrap();
    let read = tablet.reconcile_tip().await.unwrap();
    assert!(read.unresolved.is_empty(), "{read:?}");
}
