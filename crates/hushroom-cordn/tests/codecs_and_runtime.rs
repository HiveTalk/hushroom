//! Step 3d verification:
//! 1. Encrypted media interop (`cordn-em-v1` ChaCha20-Poly1305) against `conformance/fixtures/gen/media-*`
//! 2. `cordn-web-backup` v1 + `BackupEnvelope` PBKDF2/NIP-44 against `cordn-core` backup fixtures
//! 3. Cordn chat annotations (deletes, reactions + withdrawal, edits, pins), NIP-88 polls, LWW folders
//! 4. Multi-account `AccountRuntime` E2E over `InMemoryRelay` + `FakeCordnServer` (+ local HTTP Blossom stub)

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
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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
    assert!(doc.staircase.is_none());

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

async fn start_fake_blossom() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
    let base_url = format!("http://127.0.0.1:{port}");
    let base_clone = base_url.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let store = store.clone();
            let base = base_clone.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let hdrs = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdrs.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + content_len
                    {
                        break;
                    }
                }
                let Some(end) = header_end else {
                    return;
                };
                let head = String::from_utf8_lossy(&buf[..end]).to_string();
                let body = &buf[end..buf.len().min(end + content_len)];
                let first_line = head.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                if method == "HEAD" && path == "/upload" {
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                } else if method == "PUT" && path == "/upload" {
                    let sha = hex::encode(Sha256::digest(body));
                    store.lock().unwrap().insert(sha.clone(), body.to_vec());
                    let resp_body = format!(
                        "{{\"url\":\"{base}/{sha}\",\"sha256\":\"{sha}\",\"size\":{}}}",
                        body.len()
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if method == "GET" {
                    let key = path.trim_start_matches('/').split('.').next().unwrap_or("");
                    let found = { store.lock().unwrap().get(key).cloned() };
                    if let Some(data) = found {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(hdr.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    } else {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                }
            });
        }
    });
    base_url
}

#[tokio::test]
async fn runtime_two_account_e2e_over_fake_cordn() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let blossom_url = start_fake_blossom().await;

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
    let bob_group = bob.accept_welcome(&welcomes[0]).await.unwrap();
    assert_eq!(bob_group.gid, created.gid);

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
    let c_welcomes = charlie.store_pending_welcomes().unwrap();
    charlie.accept_welcome(&c_welcomes[0]).await.unwrap();

    // Alice sends a message in the new epoch; Bob & Charlie both receive it
    alice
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
        .unwrap_err();
    assert!(
        err.to_string().contains("different identity"),
        "unexpected error: {err}"
    );
    assert!(
        alice
            .merge_backup_json(&exported, Some("wrong-pass"))
            .is_err()
    );
    let before = alice.store_messages(&created.gid).unwrap().len();
    let stats = alice
        .merge_backup_json(&exported, Some("passphrase-e2e"))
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
