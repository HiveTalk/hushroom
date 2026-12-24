//! Step 3d verification:
//! 1. Encrypted media interop (`cordn-em-v1` ChaCha20-Poly1305) against `conformance/fixtures/gen/media-*`
//! 2. `cordn-web-backup` v1 + `BackupEnvelope` PBKDF2/NIP-44 against `cordn-core` backup fixtures
//! 3. Cordn chat annotations (deletes, reactions + withdrawal, edits, pins), NIP-88 polls, LWW folders
//! 4. Multi-account `AccountRuntime` E2E over `InMemoryRelay` + `FakeCordnServer` (+ local HTTP Blossom stub)

#[path = "support/blossom.rs"]
mod blossom;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hushroom_cordn::blossom::BlossomClient;
use hushroom_cordn::chat::folders::FolderDoc;
use hushroom_cordn::chat::kinds::{
    KIND_DELETION, KIND_EDIT, KIND_PIN, KIND_POLL, KIND_POLL_RESPONSE, KIND_REACTION, KIND_TEXT,
    KIND_THREAD_REPLY,
};
use hushroom_cordn::chat::polls::{self, PollDraft, PollType};
use hushroom_cordn::chat::references::{
    MessageTarget, PinOp, delete_tags, edit_tags, parse_mentions, parse_thread, pin_tags,
    reaction_tags, text_outbound,
};
use hushroom_cordn::chat::{AnnotationIndex, ChatMessageLike};
use hushroom_cordn::codec::Envelope;
use hushroom_cordn::codec::backup::{BackupCodec, BackupEnvelope, BackupLock};
use hushroom_cordn::codec::imeta::{EmojiMedia, Imeta, MediaReference};
use hushroom_cordn::codec::media::{self, MEDIA_VERSION, blob_address};
use hushroom_cordn::codec::sealed::SealedPayload;
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::mls::codecs::{CordnGroup, ProcessOutcome};
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::runtime::{AccountRuntime, RuntimeEvent, TransportOverride};
use hushroom_cordn::store::{CordnStore, can_restore};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;

fn gen_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance/gen")
}

fn backup_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/backup")
}

#[test]
fn media_interop_matches_cordn_web() {
    let dir = gen_dir();
    let key = hex::decode(
        std::fs::read_to_string(dir.join("media-key.hex"))
            .unwrap()
            .trim(),
    )
    .unwrap();
    let plain = std::fs::read(dir.join("media-plain.bin")).unwrap();
    let blob = B64
        .decode(
            std::fs::read_to_string(dir.join("media-blob.b64"))
                .unwrap()
                .trim(),
        )
        .unwrap();
    let tag_json = std::fs::read_to_string(dir.join("media-imeta.json")).unwrap();
    let tag: Vec<String> = serde_json::from_str(&tag_json).unwrap();

    let mref = Imeta::parse(&tag).expect("parse imeta");
    assert_eq!(mref.filename, "vec 🪜.txt");
    assert_eq!(mref.dim.as_deref(), Some("1x1"));
    assert!(mref.is_supported_version());
    assert_eq!(
        mref.url.rsplit('/').next().unwrap(),
        hex::encode(blob_address(&blob))
    );

    let dec = media::decrypt_ref(&key, &blob, &mref).expect("decrypt fixture blob");
    assert_eq!(hex::encode(Sha256::digest(&dec)), mref.plaintext_hash_hex);
    // Normalize Windows CRLF if git checked out media-plain.bin with CRLF
    let plain_lf: Vec<u8> = plain
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| if w == b"\r\n" { None } else { Some(plain[i]) })
        .chain(plain.last().copied())
        .collect();
    assert!(dec == plain || dec == plain_lf);
    assert_eq!(Imeta::build(&mref), tag);

    // Reverse encryption round-trip
    let sample = "rust encrypted-media ✓\n".repeat(30);
    let enc = media::encrypt(&key, sample.as_bytes(), "text/plain", "r 🪜.txt").unwrap();
    let mut r2 = MediaReference {
        url: format!("https://cdn.example/{}", enc.blob_address_hex()),
        mime: "text/plain".into(),
        filename: "r 🪜.txt".into(),
        plaintext_hash_hex: enc.plaintext_hash_hex(),
        nonce_hex: enc.nonce_hex(),
        version: MEDIA_VERSION.into(),
        dim: Some("10x20".into()),
        blurhash: None,
        thumbhash: None,
        alt: Some("from rust".into()),
        duration_ms: None,
        waveform: None,
    };
    let built = Imeta::build(&r2);
    let parsed2 = Imeta::parse(&built).unwrap();
    assert_eq!(
        media::decrypt_ref(&key, &enc.blob, &parsed2).unwrap(),
        sample.as_bytes()
    );

    // EmojiMedia tag round-trip
    r2.dim = None;
    let etag = EmojiMedia::build("monero", &r2);
    let found_emoji = EmojiMedia::find(&[etag]);
    assert_eq!(
        found_emoji.get("monero").unwrap().media.filename,
        "r 🪜.txt"
    );
}

#[test]
fn backup_codec_and_envelope_match_cordn_web() {
    let dir = backup_dir();
    let plain_fixture = std::fs::read_to_string(dir.join("cordn-web-plain.json")).unwrap();
    let doc = BackupCodec::decode(&plain_fixture).expect("decode plain backup");
    assert_eq!(doc.accounts.len(), 1);
    assert_eq!(doc.coordinators.len(), 1);
    assert_eq!(doc.groups.len(), 1);
    assert_eq!(doc.groups[0].messages.len(), 3);
    assert!(doc.extension.is_none());

    // Unknown fields survive decode -> encode pass
    let re_encoded = BackupCodec::encode(&doc).unwrap();
    let orig_val: Value = serde_json::from_str(&plain_fixture).unwrap();
    let re_val: Value = serde_json::from_str(&re_encoded).unwrap();
    assert_eq!(
        orig_val["groups"][0]["ownerPubkey"],
        re_val["groups"][0]["ownerPubkey"]
    );
    assert_eq!(
        orig_val["coordinators"][0]["relaysResolvedAt"],
        re_val["coordinators"][0]["relaysResolvedAt"]
    );
    assert_eq!(orig_val["accounts"], re_val["accounts"]);

    // Decrypt cordn-web PBKDF2 fixture with its exact passphrase
    let locked_fixture = std::fs::read_to_string(dir.join("cordn-web-passphrase.json")).unwrap();
    assert!(BackupEnvelope::is_encrypted(&locked_fixture));
    assert_eq!(
        BackupEnvelope::lock_kind(&locked_fixture),
        BackupLock::Passphrase
    );
    let err =
        BackupEnvelope::open_with_passphrase(&locked_fixture, "wrong passphrase").unwrap_err();
    assert_eq!(err.to_string(), "Wrong passphrase or corrupted backup");

    let unlocked =
        BackupEnvelope::open_with_passphrase(&locked_fixture, "correct horse battery staple")
            .expect("open passphrase fixture");
    let doc2 = BackupCodec::decode(&unlocked).unwrap();
    assert_eq!(doc2.groups[0].id, doc.groups[0].id);

    // NIP-44 signer lock round-trip
    let signer = NostrKeys::generate();
    let sealed_nip44 =
        BackupEnvelope::seal_with_signer(&re_encoded, &signer, signer.public_key_hex()).unwrap();
    assert_eq!(
        BackupEnvelope::lock_kind(&sealed_nip44),
        BackupLock::Nip44 {
            pubkey: signer.public_key_hex().to_string()
        }
    );
    let opened_nip44 = BackupEnvelope::open_with_signer(&sealed_nip44, &signer).unwrap();
    assert_eq!(opened_nip44, re_encoded);

    // CordnStore import & export round-trip
    let tmp = tempfile::tempdir().unwrap();
    assert!(!can_restore(tmp.path()));
    let store = CordnStore::open(tmp.path()).unwrap();
    let keys = store.import_backup(&doc, None, 1_760_000_000_000).unwrap();
    assert_eq!(keys.public_key_hex(), doc.accounts[0].pubkey);
    drop(store);
    assert!(can_restore(tmp.path()));
}

/// A backup that cannot be opened or verified never reaches the folder:
/// preparation happens in memory first, so a wrong passphrase, a missing
/// secret key or a backup for another identity leaves no directory.
#[test]
fn a_failed_restore_never_opens_the_folder() {
    let dir = backup_dir();
    let locked = std::fs::read_to_string(dir.join("cordn-web-passphrase.json")).unwrap();
    let plain = std::fs::read_to_string(dir.join("cordn-web-plain.json")).unwrap();
    let relay = Arc::new(InMemoryRelay::new());

    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("never-made");

    // A wrong passphrase and a missing one both fail before the open.
    for passphrase in [Some("wrong passphrase"), None] {
        let err = AccountRuntime::restore_backup(
            &missing,
            &locked,
            passphrase,
            None,
            TransportOverride::Fixed(relay.clone()),
        )
        .err()
        .expect("a backup that does not open must fail");
        assert!(err.to_string().contains("passphrase"), "{err}");
        assert!(!missing.exists(), "the folder was opened anyway");
    }

    // A NIP-44-locked backup without its key fails the same way.
    let signer = NostrKeys::generate();
    let nip44 = BackupEnvelope::seal_with_signer(&plain, &signer, signer.public_key_hex()).unwrap();
    let err = AccountRuntime::restore_backup(
        &missing,
        &nip44,
        None,
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .err()
    .expect("a locked backup without its key must fail");
    assert!(err.to_string().contains("nsec"), "{err}");
    assert!(!missing.exists());

    // Preparation itself reports the failure and names no folder.
    assert!(AccountRuntime::prepare_backup_restore(&locked, Some("wrong"), None).is_err());

    // A prepared restore opens the folder and lands the account.
    let prepared =
        AccountRuntime::prepare_backup_restore(&plain, None, None).expect("plain fixture opens");
    let doc = BackupCodec::decode(&plain).unwrap();
    assert_eq!(
        prepared.pubkey_hex().to_ascii_lowercase(),
        doc.manifest.owner_pubkey.to_ascii_lowercase()
    );
    let pubkey = prepared.pubkey_hex().to_string();
    let runtime = AccountRuntime::restore_backup_prepared(
        &missing,
        prepared,
        TransportOverride::Fixed(relay.clone()),
    )
    .expect("prepared restore");
    assert_eq!(runtime.pubkey_hex(), pubkey);
    assert!(missing.exists());
}

#[derive(Clone)]
struct MsgItem {
    id: String,
    sender: String,
    kind: i32,
    content: String,
    tags: Vec<Vec<String>>,
    created_at: i64,
    at_ms: i64,
    cursor: i64,
}

impl ChatMessageLike for MsgItem {
    fn id(&self) -> &str {
        &self.id
    }
    fn sender(&self) -> &str {
        &self.sender
    }
    fn kind(&self) -> i32 {
        self.kind
    }
    fn content(&self) -> &str {
        &self.content
    }
    fn tags(&self) -> &[Vec<String>] {
        &self.tags
    }
    fn created_at(&self) -> i64 {
        self.created_at
    }
    fn at_ms(&self) -> i64 {
        self.at_ms
    }
    fn cursor(&self) -> i64 {
        self.cursor
    }
}

#[test]
fn chat_annotations_polls_and_folders() {
    let alice = NostrKeys::generate().public_key_hex().to_string();
    let bob = NostrKeys::generate().public_key_hex().to_string();
    let m1_target = MessageTarget {
        id: "m1".into(),
        pubkey: alice.clone(),
        kind: KIND_TEXT,
        tags: vec![],
    };
    let reply_shape = text_outbound("replied", Some(&m1_target), vec![]);
    assert_eq!(reply_shape.kind, KIND_THREAD_REPLY);
    let thread = parse_thread(&reply_shape.tags).unwrap();
    assert_eq!(thread.root_id, "m1");
    assert!(parse_mentions(&reply_shape.tags, &reply_shape.content).is_empty());

    let react_target = MessageTarget {
        id: "r1".into(),
        pubkey: bob.clone(),
        kind: KIND_REACTION,
        tags: vec![],
    };
    let poll_tags = polls::poll_tags(
        &PollDraft {
            question: "Lunch?".into(),
            option_labels: vec!["Tacos".into(), "Ramen".into()],
            poll_type: PollType::SingleChoice,
            ends_at: Some(1_700_000_000 + 3600),
        },
        1_700_000_000,
    )
    .unwrap();
    let poll_target = MessageTarget {
        id: "p1".into(),
        pubkey: alice.clone(),
        kind: KIND_POLL,
        tags: vec![],
    };
    let vote_tags = polls::response_tags(&poll_target, &["1".into()]).unwrap();

    let timeline = vec![
        MsgItem {
            id: "m1".into(),
            sender: alice.clone(),
            kind: KIND_TEXT,
            content: "hello".into(),
            tags: vec![],
            created_at: 10,
            at_ms: 10_000,
            cursor: 1,
        },
        MsgItem {
            id: "e1".into(),
            sender: alice.clone(),
            kind: KIND_EDIT,
            content: "hello edited".into(),
            tags: edit_tags(&m1_target, vec![]),
            created_at: 11,
            at_ms: 11_000,
            cursor: 2,
        },
        // Unauthorized edit by Bob must be ignored
        MsgItem {
            id: "e2".into(),
            sender: bob.clone(),
            kind: KIND_EDIT,
            content: "spoofed".into(),
            tags: edit_tags(&m1_target, vec![]),
            created_at: 12,
            at_ms: 12_000,
            cursor: 3,
        },
        MsgItem {
            id: "r1".into(),
            sender: bob.clone(),
            kind: KIND_REACTION,
            content: "👍".into(),
            tags: reaction_tags(&m1_target),
            created_at: 13,
            at_ms: 13_000,
            cursor: 4,
        },
        // Withdraw reaction r1 via kind-5 deletion
        MsgItem {
            id: "d_r1".into(),
            sender: bob.clone(),
            kind: KIND_DELETION,
            content: "".into(),
            tags: delete_tags(&react_target),
            created_at: 14,
            at_ms: 14_000,
            cursor: 5,
        },
        MsgItem {
            id: "r2".into(),
            sender: alice.clone(),
            kind: KIND_REACTION,
            content: "🎉".into(),
            tags: reaction_tags(&m1_target),
            created_at: 15,
            at_ms: 15_000,
            cursor: 6,
        },
        MsgItem {
            id: "pin1".into(),
            sender: bob.clone(),
            kind: KIND_PIN,
            content: "".into(),
            tags: pin_tags(&m1_target, PinOp::Add),
            created_at: 16,
            at_ms: 16_000,
            cursor: 7,
        },
        MsgItem {
            id: "p1".into(),
            sender: alice.clone(),
            kind: KIND_POLL,
            content: "Lunch?".into(),
            tags: poll_tags,
            created_at: 20,
            at_ms: 20_000,
            cursor: 8,
        },
        MsgItem {
            id: "v1".into(),
            sender: bob.clone(),
            kind: KIND_POLL_RESPONSE,
            content: "Voted: Ramen".into(),
            tags: vote_tags,
            created_at: 21,
            at_ms: 21_000,
            cursor: 9,
        },
    ];

    let idx = AnnotationIndex::build(&timeline);
    assert_eq!(idx.effective_content("m1", "hello"), "hello edited");
    assert!(idx.is_pinned("m1"));
    assert_eq!(idx.reactions["m1"].len(), 1);
    assert_eq!(idx.reactions["m1"][0].emoji, "🎉");

    let tallies = polls::build_tallies(&timeline, &bob, 1_700_000_000);
    let tally = &tallies["p1"];
    assert_eq!(tally.participants, 1);
    assert_eq!(tally.options[1].count, 1);
    assert_eq!(tally.selection, vec!["1".to_string()]);

    // LWW FolderDoc merge
    let (doc_a, fid) = FolderDoc::default().create("Work", 100, "devA").unwrap();
    let doc_b = FolderDoc::decode(&doc_a.encode()).move_chat("g1", Some(&fid), 105, "devB");
    let merged = doc_a.merge(&doc_b);
    assert_eq!(merged.folder_of("g1"), Some(fid.as_str()));
}

#[tokio::test]
async fn runtime_two_account_e2e_over_fake_cordn() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let blossom_url = blossom::start().await;

    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let charlie_dir = tempfile::tempdir().unwrap();

    // Seed blossom server into local stores before runtime start.
    for d in [alice_dir.path(), bob_dir.path(), charlie_dir.path()] {
        let s = CordnStore::open(d).unwrap();
        s.set_blossom_servers(std::slice::from_ref(&blossom_url))
            .unwrap();
    }

    let alice = AccountRuntime::create_identity(
        alice_dir.path(),
        Some("Alice"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let bob = AccountRuntime::create_identity(
        bob_dir.path(),
        Some("Bob"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let charlie = AccountRuntime::create_identity(
        charlie_dir.path(),
        Some("Charlie"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();

    for rt in [&alice, &bob, &charlie] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.update_coordinator_label(&coord_pk, "Hushwire Pro")
            .await
            .unwrap();
        assert_eq!(rt.store_coordinators().unwrap()[0].label, "Hushwire Pro");
        assert!(
            rt.update_coordinator_label(&coord_pk, &"x".repeat(65))
                .await
                .is_err()
        );
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }

    // Also sanity check BlossomClient auth event builder
    let auth_ev =
        BlossomClient::auth_event(alice.keys(), "upload", &blossom_url, None, "test").unwrap();
    assert_eq!(auth_ev.kind, 24242);

    // 1. Alice creates a group and directly invites Bob
    let created = alice
        .create_group(Some(&coord_pk), "E2E Room", "Rust Cordn", vec![], None)
        .await
        .unwrap();
    let invited = alice
        .invite_members(&created.gid, &[bob.pubkey_hex()])
        .await
        .unwrap();
    assert_eq!(invited, vec![bob.pubkey_hex()]);

    // Bob polls inbox & accepts Welcome
    let (new_w, _) = bob.poll_inbox().await.unwrap();
    assert_eq!(new_w, 1);
    let welcomes = bob.store_pending_welcomes().unwrap();
    assert_eq!(welcomes.len(), 1);
    // The invitation says what it is for before it is answered, and reading
    // it does not spend the key package the join needs.
    assert_eq!(welcomes[0].gid.as_deref(), Some(created.gid.as_str()));
    assert_eq!(welcomes[0].group_name.as_deref(), Some("E2E Room"));
    assert_eq!(
        welcomes[0].sender_pk.as_deref(),
        Some(alice.pubkey_hex().to_string().as_str())
    );
    assert_eq!(welcomes[0].member_count, Some(2));
    assert_eq!(bob.read_pending_welcomes().unwrap(), 0, "read once");
    let bob_group = bob.accept_welcome(&welcomes[0]).await.unwrap();
    assert_eq!(bob_group.gid, created.gid);

    // Bob is no admin of Alice's group. Every other member would refuse an
    // addition of his, so he does not make one: his group stays where it
    // was, nothing is left waiting to land, and Charlie is sent nothing.
    let refused = bob
        .invite_members(&created.gid, &[charlie.pubkey_hex()])
        .await
        .expect_err("a member who is no admin cannot add anyone");
    assert!(
        refused
            .to_string()
            .contains("Only group admins can add members"),
        "{refused}"
    );
    let bob_after = bob.store_group(&created.gid).unwrap().unwrap();
    assert_eq!(bob_after.epoch, bob_group.epoch);
    assert_eq!(bob_after.state_bytes, bob_group.state_bytes);
    assert_eq!(charlie.poll_inbox().await.unwrap().0, 0);
    assert!(charlie.store_pending_welcomes().unwrap().is_empty());

    // 2. Alice sends text + encrypted Blossom attachment; Bob replies, reacts, pins, creates poll
    let mut alice_events = alice.subscribe();
    let m1 = alice
        .send_text(&created.gid, "hi bob from rust!", None)
        .await
        .unwrap();
    // The message is announced as pending before the coordinator answers,
    // then as added, under the same event id.
    let mut order = Vec::new();
    while let Ok(event) = alice_events.try_recv() {
        match event {
            RuntimeEvent::MessagePending { message, .. } => {
                order.push(("pending", message.event_id))
            }
            RuntimeEvent::MessagesAdded { messages, .. } => {
                order.extend(messages.into_iter().map(|m| ("added", m.event_id)));
            }
            RuntimeEvent::MessageFailed { event_id, .. } => order.push(("failed", event_id)),
            _ => {}
        }
    }
    assert_eq!(
        order,
        vec![
            ("pending", m1.event_id.clone()),
            ("added", m1.event_id.clone())
        ]
    );
    assert_eq!(bob.catch_up_group(&created.gid).await.unwrap(), 1);

    let secret_file = b"super secret attachment payload";
    let m_media = alice
        .send_media(
            &created.gid,
            "secret.txt",
            "text/plain",
            secret_file,
            "check attachment",
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(bob.catch_up_group(&created.gid).await.unwrap(), 1);
    let bob_msgs = bob.store_messages(&created.gid).unwrap();
    let media_row = bob_msgs
        .iter()
        .find(|m| m.event_id == m_media.event_id)
        .unwrap();
    let imeta = Imeta::find(&media_row.tags).unwrap();
    // The sender keeps a copy as it sends; the one who receives has none
    // until it downloads, and reading the cache fetches nothing.
    assert_eq!(
        alice.kept_media(&imeta).await.unwrap().as_deref(),
        Some(&secret_file[..])
    );
    assert_eq!(bob.kept_media(&imeta).await.unwrap(), None);
    // Saved as it downloads, through a hidden file that takes the name only
    // once the blob is authenticated; a failed save leaves nothing, and an
    // older file under the name stays as it was.
    let saves = tempfile::tempdir().unwrap();
    let saved = saves.path().join("secret.txt");
    let bob_key = media_row.media_key.as_deref().unwrap();
    bob.save_media(&imeta, bob_key, &saved).await.unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), secret_file);
    std::fs::write(&saved, b"older").unwrap();
    let wrong_key = vec![0u8; bob_key.len()];
    assert!(matches!(
        bob.save_media(&imeta, &wrong_key, &saved).await,
        Err(hushroom_cordn::runtime::SaveMediaError::Download(_))
    ));
    assert_eq!(std::fs::read(&saved).unwrap(), b"older");
    assert_eq!(
        std::fs::read_dir(saves.path()).unwrap().count(),
        1,
        "no part file is left behind"
    );
    let downloaded = bob
        .download_media(&imeta, media_row.media_key.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(downloaded, secret_file);

    let m1_target = MessageTarget {
        id: m1.event_id.clone(),
        pubkey: m1.sender.clone(),
        kind: m1.kind,
        tags: m1.tags.clone(),
    };
    bob.send_text(&created.gid, "got your image!", Some(&m1_target))
        .await
        .unwrap();
    bob.send_react(&created.gid, &m1_target, "🔥")
        .await
        .unwrap();
    bob.send_pin(&created.gid, &m1_target, true).await.unwrap();
    let poll_msg = bob
        .send_poll(
            &created.gid,
            &PollDraft {
                question: "Ship?".into(),
                option_labels: vec!["Yes".into(), "Now".into()],
                poll_type: PollType::SingleChoice,
                ends_at: None,
            },
        )
        .await
        .unwrap();

    alice.catch_up_group(&created.gid).await.unwrap();
    let alice_msgs = alice.store_messages(&created.gid).unwrap();
    let poll_target = MessageTarget {
        id: poll_msg.event_id.clone(),
        pubkey: poll_msg.sender.clone(),
        kind: poll_msg.kind,
        tags: poll_msg.tags.clone(),
    };
    alice
        .send_vote(&created.gid, &poll_target, &["1".into()], None)
        .await
        .unwrap();

    // 3. Charlie joins via share link -> join_request -> Alice approves -> Charlie accepts Welcome
    let share_link = alice.share_group_link(&created.gid, true).unwrap();
    assert!(share_link.contains("cordn1"));
    let req_ref = charlie.request_join_link(&share_link).await.unwrap();
    assert_eq!(req_ref.gid, created.gid);

    let (_, new_joins) = alice.poll_inbox().await.unwrap();
    assert_eq!(new_joins, 1);
    let joins = alice.store_pending_join_requests().unwrap();
    assert_eq!(joins.len(), 1);
    alice.approve_join_request(&joins[0]).await.unwrap();

    let (charlie_w, _) = charlie.poll_inbox().await.unwrap();
    assert_eq!(charlie_w, 1);
    // The join by link's welcome opens by itself; nothing is left to
    // accept by hand.
    let charlie_group = charlie.store_group(&created.gid).unwrap().unwrap();
    assert_eq!(charlie_group.gid, created.gid);
    assert!(charlie.store_pending_welcomes().unwrap().is_empty());

    // Alice sends a message in the new epoch; Bob & Charlie both receive it
    let welcome = alice
        .send_text(&created.gid, "welcome charlie!", None)
        .await
        .unwrap();
    bob.catch_up_group(&created.gid).await.unwrap();
    charlie.catch_up_group(&created.gid).await.unwrap();
    assert!(
        bob.store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "welcome charlie!")
    );
    assert!(
        charlie
            .store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "welcome charlie!")
    );

    // Only the author gets an update for a reaction. It is not a mention,
    // and a later, real mention survives a partial read through the reaction.
    let counts = |rt: &AccountRuntime| {
        let group = rt.store_group_info(&created.gid).unwrap().unwrap();
        (group.unread_count, group.mention_count)
    };
    for rt in [&alice, &bob, &charlie] {
        rt.mark_group_read(&created.gid).unwrap();
    }
    let target = MessageTarget {
        id: welcome.event_id,
        pubkey: welcome.sender,
        kind: welcome.kind,
        tags: welcome.tags,
    };
    let reaction = bob.send_react(&created.gid, &target, "+").await.unwrap();
    alice.catch_up_group(&created.gid).await.unwrap();
    charlie.catch_up_group(&created.gid).await.unwrap();
    assert_eq!(counts(&alice), (1, 0));
    assert_eq!(counts(&bob), (0, 0));
    assert_eq!(counts(&charlie), (0, 0));
    bob.send_text(&created.gid, &format!("hi nostr:{}", alice.npub()), None)
        .await
        .unwrap();
    alice.catch_up_group(&created.gid).await.unwrap();
    assert_eq!(counts(&alice), (2, 1));
    assert!(
        alice
            .mark_group_read_through(&created.gid, &reaction.event_id)
            .unwrap()
    );
    assert_eq!(counts(&alice), (1, 1));

    // Check annotation fold on Alice's view
    let alice_idx = AnnotationIndex::build(
        &alice_msgs
            .iter()
            .map(|m| MsgItem {
                id: m.event_id.clone(),
                sender: m.sender.clone(),
                kind: m.kind,
                content: m.content.clone(),
                tags: m.tags.clone(),
                created_at: m.created_at,
                at_ms: m.at_ms,
                cursor: m.cursor,
            })
            .collect::<Vec<_>>(),
    );
    assert!(alice_idx.is_pinned(&m1.event_id));
    assert_eq!(alice_idx.reactions[&m1.event_id][0].emoji, "🔥");

    // 4. Backup export & restore into fresh directory
    let exported = alice
        .export_backup_json(Some("passphrase-e2e"), true, "0.1.0-test")
        .unwrap();
    let restore_dir = tempfile::tempdir().unwrap();
    let restored = AccountRuntime::restore_backup(
        restore_dir.path(),
        &exported,
        Some("passphrase-e2e"),
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    assert_eq!(restored.pubkey_hex(), alice.pubkey_hex());
    assert!(
        restored
            .store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "welcome charlie!")
    );

    // 4b. Merge-import into a live session: a foreign identity's backup is
    // refused, the owner's own backup merges idempotently (INSERT OR IGNORE),
    // and a wrong passphrase fails cleanly.
    let err = bob
        .merge_backup_json(&exported, Some("passphrase-e2e"))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("different identity"),
        "unexpected error: {err}"
    );
    assert!(
        alice
            .merge_backup_json(&exported, Some("wrong-pass"))
            .await
            .is_err()
    );
    let before = alice.store_messages(&created.gid).unwrap().len();
    let stats = alice
        .merge_backup_json(&exported, Some("passphrase-e2e"))
        .await
        .unwrap();
    assert!(stats.groups >= 1);
    assert_eq!(alice.store_messages(&created.gid).unwrap().len(), before);

    // 5. Alice removes Charlie (3 -> 2 members) and Bob & Alice continue chatting across epoch
    let after_rm = alice
        .remove_member(&created.gid, &charlie.npub())
        .await
        .unwrap();
    assert_eq!(after_rm.member_count, 2);
    assert_eq!(
        after_rm.other_member.as_deref(),
        Some(bob.pubkey_hex().as_str())
    );

    alice
        .send_text(&created.gid, "just us two again", None)
        .await
        .unwrap();
    bob.catch_up_group(&created.gid).await.unwrap();
    let bob_after = bob.store_group(&created.gid).unwrap().unwrap();
    assert_eq!(bob_after.member_count, 2);
    assert!(
        bob.store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "just us two again")
    );

    // 6. Bob leaves group locally
    bob.leave_group(&created.gid).await.unwrap();
    assert!(bob.store_snapshot_groups().unwrap().is_empty());
}

/// An admin makes another member an admin, and that member can then do what
/// admins do, the first admin's removal from the list included. Everyone
/// follows each change, and whoever is not an admin makes none.
#[tokio::test]
async fn an_admin_names_another_admin_who_can_then_act_as_one() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let make = |i: usize, name: &str| {
        AccountRuntime::create_identity(
            dirs[i].path(),
            Some(name),
            TransportOverride::Fixed(relay.clone()),
        )
        .unwrap()
    };
    let (alice, bob, charlie) = (make(0, "Alice"), make(1, "Bob"), make(2, "Charlie"));
    for rt in [&alice, &bob, &charlie] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }
    let (a, b, c) = (
        alice.pubkey_hex().to_string(),
        bob.pubkey_hex().to_string(),
        charlie.pubkey_hex().to_string(),
    );

    let gid = alice
        .create_group(Some(&coord_pk), "Admins", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice
        .invite_members(&gid, &[b.clone(), c.clone()])
        .await
        .unwrap();
    for rt in [&bob, &charlie] {
        rt.poll_inbox().await.unwrap();
        let welcomes = rt.store_pending_welcomes().unwrap();
        rt.accept_welcome(&welcomes[0]).await.unwrap();
    }
    let admins = |rt: &AccountRuntime| {
        rt.store_group(&gid)
            .unwrap()
            .unwrap()
            .metadata
            .unwrap()
            .admin_pubkeys
    };
    let epoch = |rt: &AccountRuntime| rt.store_group(&gid).unwrap().unwrap().epoch;
    assert_eq!(admins(&alice), vec![a.clone()]);

    // Bob is no admin: he names nobody, and his group stays where it was.
    let before = epoch(&bob);
    let refused = bob.set_member_admin(&gid, &c, true).await.unwrap_err();
    assert!(
        refused.to_string().contains("Only group admins"),
        "{refused}"
    );
    assert_eq!(epoch(&bob), before);
    // The only admin does not step down, and nobody outside is named.
    let refused = alice.set_member_admin(&gid, &a, false).await.unwrap_err();
    assert!(refused.to_string().contains("only admin"), "{refused}");
    let outsider = "7".repeat(64);
    let refused = alice
        .set_member_admin(&gid, &outsider, true)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("not a member"), "{refused}");
    assert_eq!(epoch(&alice), before);

    // Alice makes Bob an admin, and all three follow.
    let meta = alice.set_member_admin(&gid, &b, true).await.unwrap();
    assert_eq!(meta.admin_pubkeys, vec![a.clone(), b.clone()]);
    assert_eq!(meta.name, "Admins", "the rest of the settings is kept");
    for rt in [&bob, &charlie] {
        rt.catch_up_group(&gid).await.unwrap();
        assert_eq!(admins(rt), vec![a.clone(), b.clone()]);
        assert_eq!(epoch(rt), epoch(&alice));
        let said = rt.store_messages(&gid).unwrap();
        assert!(
            said.iter().any(|m| m.content.ends_with("is now an admin")),
            "the timeline says it"
        );
    }
    assert!(
        alice
            .store_messages(&gid)
            .unwrap()
            .iter()
            .any(|m| m.content.starts_with("Made ") && m.content.ends_with(" an admin"))
    );

    // Bob acts as an admin: he takes Alice off the list. She follows, and
    // from then on she changes nothing.
    let meta = bob.set_member_admin(&gid, &a, false).await.unwrap();
    assert_eq!(meta.admin_pubkeys, vec![b.clone()]);
    for rt in [&alice, &charlie] {
        rt.catch_up_group(&gid).await.unwrap();
        assert_eq!(admins(rt), vec![b.clone()]);
        assert_eq!(epoch(rt), epoch(&bob));
    }
    let settled = epoch(&alice);
    let refused = alice.set_member_admin(&gid, &c, true).await.unwrap_err();
    assert!(
        refused.to_string().contains("Only group admins"),
        "{refused}"
    );
    let refused = alice.remove_member(&gid, &c).await.unwrap_err();
    assert!(
        refused.to_string().contains("Only group admins"),
        "{refused}"
    );
    assert_eq!(epoch(&alice), settled);

    // The group still reads itself: all three are on one epoch.
    charlie.send_text(&gid, "still here", None).await.unwrap();
    for rt in [&alice, &bob] {
        rt.catch_up_group(&gid).await.unwrap();
        let last = rt.store_messages(&gid).unwrap();
        assert_eq!(last.last().unwrap().content, "still here");
    }
}

#[tokio::test]
async fn a_message_larger_than_a_coordinator_takes_is_refused_and_costs_nothing() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let make = |i: usize, name: &str| {
        AccountRuntime::create_identity(
            dirs[i].path(),
            Some(name),
            TransportOverride::Fixed(relay.clone()),
        )
        .unwrap()
    };
    let (alice, bob) = (make(0, "Alice"), make(1, "Bob"));
    for rt in [&alice, &bob] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }
    let gid = alice
        .create_group(Some(&coord_pk), "Sizes", "", vec![], None)
        .await
        .unwrap()
        .gid;
    alice
        .invite_members(&gid, &[bob.pubkey_hex().to_string()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();

    let too_long = "a".repeat(hushroom_cordn::contextvm::coordinator::PAYLOAD_MOST);
    let refused = alice.send_text(&gid, &too_long, None).await.unwrap_err();
    assert!(
        refused.to_string().contains("too long to send"),
        "{refused}"
    );

    // The refused message spent nothing: the next one opens for Bob, which
    // it would not if it had been made further along than the group knows.
    alice.send_text(&gid, "short", None).await.unwrap();
    bob.catch_up_group(&gid).await.unwrap();
    let heard: Vec<String> = bob
        .store_messages(&gid)
        .unwrap()
        .into_iter()
        .filter(|m| m.kind == 9)
        .map(|m| m.content)
        .collect();
    assert_eq!(heard, vec!["short".to_string()]);
}

#[tokio::test]
async fn a_groups_icon_and_picture_reach_its_members_and_an_unchanged_edit_changes_nothing() {
    use hushroom_cordn::runtime::GroupEdit;
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let make = |i: usize, name: &str| {
        AccountRuntime::create_identity(
            dirs[i].path(),
            Some(name),
            TransportOverride::Fixed(relay.clone()),
        )
        .unwrap()
    };
    let (alice, bob) = (make(0, "Alice"), make(1, "Bob"));
    for rt in [&alice, &bob] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }
    let gid = alice
        .create_group(Some(&coord_pk), "Pictures", "what it is for", vec![], None)
        .await
        .unwrap()
        .gid;
    alice
        .invite_members(&gid, &[bob.pubkey_hex().to_string()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();
    let settings = |rt: &AccountRuntime| rt.store_group(&gid).unwrap().unwrap().metadata.unwrap();
    let epoch = |rt: &AccountRuntime| rt.store_group(&gid).unwrap().unwrap().epoch;

    let edit = GroupEdit {
        icon: Some(" 🪢 ".into()),
        image_url: Some("https://pics.example/knot.png".into()),
        ..GroupEdit::default()
    };
    alice.edit_group(&gid, &edit).await.unwrap();
    bob.catch_up_group(&gid).await.unwrap();
    for rt in [&alice, &bob] {
        let seen = settings(rt);
        assert_eq!(seen.icon.as_deref(), Some("🪢"));
        assert_eq!(
            seen.image_url.as_deref(),
            Some("https://pics.example/knot.png")
        );
        // What the edit left out is as it was.
        assert_eq!(seen.name, "Pictures");
        assert_eq!(seen.description.as_deref(), Some("what it is for"));
    }

    // The same edit again is no change, and no commit is made for it.
    let before = epoch(&alice);
    alice.edit_group(&gid, &edit).await.unwrap();
    assert_eq!(epoch(&alice), before);

    // An address that is no web address is refused before anything is sent.
    let refused = alice
        .edit_group(
            &gid,
            &GroupEdit {
                image_url: Some("file:///etc/passwd".into()),
                ..GroupEdit::default()
            },
        )
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("web address"), "{refused}");
    assert_eq!(epoch(&alice), before);

    // An empty field takes the icon or the picture away.
    alice
        .edit_group(
            &gid,
            &GroupEdit {
                icon: Some(String::new()),
                image_url: Some(String::new()),
                ..GroupEdit::default()
            },
        )
        .await
        .unwrap();
    bob.catch_up_group(&gid).await.unwrap();
    assert_eq!(settings(&bob).icon, None);
    assert_eq!(settings(&bob).image_url, None);
}

#[tokio::test]
async fn cordn_wire_interop_authenticated_data_and_dynamic_stream_resubscribe() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();

    let alice_dir = tempfile::tempdir().unwrap();
    let bob_dir = tempfile::tempdir().unwrap();
    let alice = AccountRuntime::create_identity(
        alice_dir.path(),
        Some("Alice"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let bob = AccountRuntime::create_identity(
        bob_dir.path(),
        Some("Bob"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();

    for rt in [&alice, &bob] {
        rt.add_coordinator(&coord_pk, Some("Local"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }

    // Start Bob's coordinator stream BEFORE Bob belongs to any group (0 groups).
    let bob_loop = bob.start_stream_loop(coord_pk.clone()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let created = alice
        .create_group(Some(&coord_pk), "Wire Spec", "", vec![], None)
        .await
        .unwrap();
    alice
        .invite_members(&created.gid, &[bob.pubkey_hex()])
        .await
        .unwrap();

    // Wait briefly for Bob's poll or manually poll inbox & accept welcome while bob_loop is running.
    assert_eq!(bob.poll_inbox().await.unwrap().0, 1);
    let welcomes = bob.store_pending_welcomes().unwrap();
    bob.accept_welcome(&welcomes[0]).await.unwrap();

    // Snapshot Bob's epoch state right after join to inspect raw MLS authenticated_data.
    let mut spy_bob =
        CordnGroup::restore_snapshot(&bob.store_group(&created.gid).unwrap().unwrap().state_bytes)
            .unwrap();

    // Alice sends a live message -> Bob's already-running stream must dynamically resubscribe and ingest it!
    alice
        .send_text(&created.gid, "live after welcome accept", None)
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if bob
            .store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "live after welcome accept")
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for dynamic stream resubscribe to deliver live message"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // Verify wire authenticated_data == alice pubkey hex (Cordn spec/02), NOT gid.
    let wire_msgs = coord.messages.lock().await;
    let last_wire = wire_msgs.get(&created.gid).unwrap().last().unwrap();
    let payload_key = spy_bob.exporter_group_payload().unwrap();
    let unsealed = SealedPayload::unseal(&payload_key, &last_wire.msg_64).unwrap();
    match spy_bob.process_with_admin_policy(&unsealed) {
        ProcessOutcome::Application {
            sender_identity_hex,
            authenticated_data,
            ..
        } => {
            assert_eq!(sender_identity_hex, alice.pubkey_hex());
            assert_eq!(authenticated_data, alice.pubkey_hex().as_bytes());
            assert_ne!(authenticated_data, created.gid.as_bytes());
        }
        other => panic!("expected Application outcome, got {other:?}"),
    }
    drop(wire_msgs);

    // Verify Alice rejects a forged/misbound AAD (gid.as_bytes()) and accepts Bob's pubkey AAD.
    let mut forged_bob = CordnGroup::restore_snapshot(&spy_bob.snapshot().unwrap()).unwrap();
    let bad_env = Envelope::build(
        bob.pubkey_hex(),
        KIND_TEXT as u16,
        vec![],
        "bad aad",
        1_700_000_001,
    );
    let bad_mls = forged_bob
        .encrypt_application(&bad_env.encode(), created.gid.as_bytes())
        .unwrap();
    let bad_sealed =
        SealedPayload::seal(&forged_bob.exporter_group_payload().unwrap(), &bad_mls).unwrap();
    bob.session(&coord_pk)
        .await
        .unwrap()
        .msg_post(&created.gid, &bad_sealed)
        .await
        .unwrap();

    alice.catch_up_group(&created.gid).await.unwrap();
    assert!(
        !alice
            .store_messages(&created.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "bad aad"),
        "message with gid as AAD must be rejected per Cordn spec"
    );

    bob_loop.abort();
}

/// A file's caption carries its custom emoji as cordn.net sends them: an
/// `emoji-media` tag on the file's own message, sealed under the same key as
/// the file, so the member who opens the file opens the emoji too; other
/// tags the caption names ride along.
#[tokio::test]
async fn a_files_caption_carries_its_custom_emoji() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let blossom_url = blossom::start().await;
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    for d in &dirs {
        CordnStore::open(d.path())
            .unwrap()
            .set_blossom_servers(std::slice::from_ref(&blossom_url))
            .unwrap();
    }
    let alice = AccountRuntime::create_identity(
        dirs[0].path(),
        Some("Alice"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let bob = AccountRuntime::create_identity(
        dirs[1].path(),
        Some("Bob"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    for rt in [&alice, &bob] {
        rt.add_coordinator(&coord_pk, Some("Local"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }
    let created = alice
        .create_group(Some(&coord_pk), "Captions", "", vec![], None)
        .await
        .unwrap();
    alice
        .invite_members(&created.gid, &[bob.pubkey_hex()])
        .await
        .unwrap();
    bob.poll_inbox().await.unwrap();
    let welcome = bob.store_pending_welcomes().unwrap().remove(0);
    bob.accept_welcome(&welcome).await.unwrap();
    alice.catch_up_group(&created.gid).await.unwrap();

    let party = b"party emoji picture".to_vec();
    let caption = hushroom_cordn::runtime::Caption {
        text: "second photo :party:".into(),
        emoji: vec![hushroom_cordn::runtime::EmojiFile {
            shortcode: "party".into(),
            filename: "party.png".into(),
            mime: "image/png".into(),
            bytes: party.clone(),
        }],
        tags: vec![vec![
            "emoji".into(),
            "party".into(),
            "https://pics.example.com/party.png".into(),
        ]],
    };
    let sent = alice
        .send_media_captioned(
            &created.gid,
            "two.png",
            "image/png",
            b"second photo",
            None,
            caption,
            None,
        )
        .await
        .unwrap();

    bob.catch_up_group(&created.gid).await.unwrap();
    let row = bob
        .store_messages(&created.gid)
        .unwrap()
        .into_iter()
        .find(|m| m.event_id == sent.event_id)
        .unwrap();
    assert_eq!(row.content, "second photo :party:");
    assert!(Imeta::find(&row.tags).is_some(), "the file is the message");
    assert!(
        row.tags
            .iter()
            .any(|t| t.first().map(String::as_str) == Some("emoji") && t[1] == "party")
    );
    let emoji = EmojiMedia::find(&row.tags).remove("party").unwrap();
    let key = row.media_key.as_deref().unwrap();
    assert_eq!(bob.download_media(&emoji.media, key).await.unwrap(), party);
}

#[tokio::test]
async fn a_join_link_keeps_a_known_coordinator_and_adds_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let coord2 = FakeCordnServer::start(relay.clone());
    let coord2_pk = coord2.keys.public_key_hex().to_string();

    let rt = AccountRuntime::create_identity(
        dir.path(),
        Some("Joiner"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    // The account already runs this coordinator under a name, relays and
    // the default flag of its own.
    rt.add_coordinator(
        &coord_pk,
        Some("My Coordinator"),
        vec!["wss://relay.example".into()],
        true,
    )
    .unwrap();

    // A link naming it, with relays of its own, must not rewrite the record.
    let gid = "11111111-2222-3333-4444-555555555555".to_owned();
    let link = hushroom_cordn::links::group_code(
        &hushroom_cordn::links::GroupRef::new(
            gid.clone(),
            Some(coord_pk.clone()),
            vec!["wss://link.example".into()],
        ),
        Some("Room"),
        None,
    )
    .unwrap();
    let req_ref = rt.request_join_link(&link).await.unwrap();
    assert_eq!(req_ref.gid, gid);
    let kept = rt
        .store_coordinators()
        .unwrap()
        .into_iter()
        .find(|c| c.pubkey == coord_pk)
        .unwrap();
    assert_eq!(kept.label, "My Coordinator");
    assert!(kept.is_default);
    assert_eq!(kept.relays, vec!["wss://relay.example".to_string()]);
    // The join request still reached the known coordinator.
    assert_eq!(coord.joins.lock().await.len(), 1);

    // A link for a coordinator the account does not have adds it, with the
    // link's relays.
    let gid2 = "99999999-8888-7777-6666-555555555555".to_owned();
    let link2 = hushroom_cordn::links::group_code(
        &hushroom_cordn::links::GroupRef::new(
            gid2.clone(),
            Some(coord2_pk.clone()),
            vec!["wss://new.example".into()],
        ),
        Some("Other Room"),
        None,
    )
    .unwrap();
    rt.request_join_link(&link2).await.unwrap();
    let added = rt
        .store_coordinators()
        .unwrap()
        .into_iter()
        .find(|c| c.pubkey == coord2_pk)
        .unwrap();
    assert!(!added.is_default);
    assert_eq!(added.relays, vec!["wss://new.example".to_string()]);
    assert_eq!(coord2.joins.lock().await.len(), 1);
}

#[tokio::test]
async fn a_requested_room_opens_after_auto_approval_but_unsolicited_welcomes_wait() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();

    let admin_dir = tempfile::tempdir().unwrap();
    let joiner_dir = tempfile::tempdir().unwrap();
    let direct_dir = tempfile::tempdir().unwrap();
    let admin = AccountRuntime::create_identity(
        admin_dir.path(),
        Some("Admin"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let joiner = AccountRuntime::create_identity(
        joiner_dir.path(),
        Some("Joiner"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let direct = AccountRuntime::create_identity(
        direct_dir.path(),
        Some("Direct"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    for rt in [&admin, &joiner, &direct] {
        rt.add_coordinator(&coord_pk, Some("Local Fake"), vec![], true)
            .unwrap();
        rt.reconcile_key_packages(&coord_pk).await.unwrap();
    }

    // Two rooms on the one coordinator admit requests on their own; a
    // third only takes direct invitations.
    let requested = admin
        .create_group(Some(&coord_pk), "Requested", "", vec![], None)
        .await
        .unwrap();
    let cancelled = admin
        .create_group(Some(&coord_pk), "Cancelled", "", vec![], None)
        .await
        .unwrap();
    let unsolicited = admin
        .create_group(Some(&coord_pk), "Unsolicited", "", vec![], None)
        .await
        .unwrap();
    admin
        .save_folders(
            &FolderDoc::default()
                .set_auto_admit_chat(&requested.gid, true, 100, "test")
                .set_auto_admit_chat(&cancelled.gid, true, 100, "test"),
        )
        .unwrap();

    // The joiner asks for both auto-admit rooms by link. Until an admin
    // approves, the requests are only requests: no group exists.
    let requested_link = admin.share_group_link(&requested.gid, false).unwrap();
    let cancelled_link = admin.share_group_link(&cancelled.gid, false).unwrap();
    joiner.request_join_link(&requested_link).await.unwrap();
    joiner.request_join_link(&cancelled_link).await.unwrap();
    let waits = joiner.store_sent_join_requests().unwrap();
    assert_eq!(waits.len(), 2);
    for gid in [&requested.gid, &cancelled.gid] {
        assert!(
            waits
                .iter()
                .any(|r| r.coordinator == coord_pk && &r.gid == gid),
            "sent request for {gid} is kept"
        );
    }
    joiner.poll_inbox().await.unwrap();
    assert!(joiner.store_group_info(&requested.gid).unwrap().is_none());
    assert!(joiner.store_group_info(&cancelled.gid).unwrap().is_none());

    // The wait is the account store's, so a restart keeps it.
    let keys = joiner.keys().as_ref().clone();
    let joiner_path = joiner_dir.path().to_path_buf();
    drop(joiner);
    let joiner =
        AccountRuntime::from_keys(&joiner_path, keys, TransportOverride::Fixed(relay.clone()))
            .unwrap();
    assert_eq!(joiner.store_sent_join_requests().unwrap().len(), 2);

    // Stop waiting on the second room before the admin's poll: its request
    // still sits with the coordinator, so approval still happens — the
    // welcome just lands in the Inbox instead of opening a room.
    joiner
        .stop_waiting_for_join(&coord_pk, &cancelled.gid)
        .unwrap();
    assert_eq!(joiner.store_sent_join_requests().unwrap().len(), 1);

    let mut joiner_events = joiner.subscribe();

    // The admin's poll alone admits both requests; no approve call happens
    // below. Direct invitations that match no sent request arrive beside
    // them: one for the joiner, one for a third identity.
    admin.poll_inbox().await.unwrap();
    admin
        .invite_members(
            &unsolicited.gid,
            &[joiner.pubkey_hex(), direct.pubkey_hex()],
        )
        .await
        .unwrap();

    // The joiner's poll brings every welcome; only the one its live
    // request named opens its room.
    joiner.poll_inbox().await.unwrap();
    assert!(joiner.store_group_info(&requested.gid).unwrap().is_some());
    assert!(joiner.store_group_info(&cancelled.gid).unwrap().is_none());
    assert!(joiner.store_group_info(&unsolicited.gid).unwrap().is_none());
    assert!(joiner.store_sent_join_requests().unwrap().is_empty());

    let pending = joiner.store_pending_welcomes().unwrap();
    for gid in [&cancelled.gid, &unsolicited.gid] {
        assert!(
            pending
                .iter()
                .any(|w| w.status == "pending" && w.gid.as_deref() == Some(gid.as_str())),
            "the welcome for {gid} stays pending in the Inbox"
        );
    }
    assert!(
        !pending
            .iter()
            .any(|w| w.gid.as_deref() == Some(requested.gid.as_str())),
        "the joined room's welcome is answered"
    );

    // The room is announced exactly once, and repeat polls neither reopen
    // it nor send the announcement again.
    let mut joined = 0;
    while let Ok(event) = joiner_events.try_recv() {
        if let RuntimeEvent::RequestedRoomJoined { gid } = event
            && gid == requested.gid
        {
            joined += 1;
        }
    }
    assert_eq!(joined, 1);
    joiner.poll_inbox().await.unwrap();
    joiner.poll_inbox().await.unwrap();
    let mut again = 0;
    while let Ok(event) = joiner_events.try_recv() {
        if let RuntimeEvent::RequestedRoomJoined { gid } = event
            && gid == requested.gid
        {
            again += 1;
        }
    }
    assert_eq!(again, 0);
    assert_eq!(joiner.store_pending_welcomes().unwrap().len(), 2);

    // A record read before its welcome was answered is stale: accepting it
    // once still joins (it was pending), answering it again does nothing,
    // and declining the answered welcome writes nothing either.
    let stale = pending
        .iter()
        .find(|w| w.gid.as_deref() == Some(unsolicited.gid.as_str()))
        .unwrap();
    joiner.accept_welcome(stale).await.unwrap();
    assert!(joiner.accept_welcome(stale).await.is_err());
    joiner.decline_welcome(stale).unwrap();
    assert!(
        joiner
            .store_group_info(&unsolicited.gid)
            .unwrap()
            .is_some_and(|g| g.status == "active")
    );

    // The third identity was only invited: its welcome waits in the Inbox
    // too, and nothing announces a room for it.
    let mut direct_events = direct.subscribe();
    direct.poll_inbox().await.unwrap();
    assert!(direct.store_group_info(&unsolicited.gid).unwrap().is_none());
    assert!(
        direct
            .store_pending_welcomes()
            .unwrap()
            .iter()
            .any(|w| w.gid.as_deref() == Some(unsolicited.gid.as_str()))
    );
    let mut direct_joined = false;
    while let Ok(event) = direct_events.try_recv() {
        if matches!(event, RuntimeEvent::RequestedRoomJoined { .. }) {
            direct_joined = true;
        }
    }
    assert!(!direct_joined);
}
