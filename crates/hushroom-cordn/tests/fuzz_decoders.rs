//! What somebody else's bytes may do to this client: nothing but be refused.
//!
//! Each test starts from real inputs (the MLS test vectors, the ts-mls
//! fixtures, messages a live group made) and feeds damaged copies of them to
//! the code that reads them. A panic, a case that hangs, or a refused
//! message that leaves the group unable to read the real one fails the test,
//! which prints the input. See `support/mutate.rs` for the knobs.

#[path = "support/mutate.rs"]
mod mutate;

use std::collections::BTreeMap;
use std::path::PathBuf;

use base64::Engine;
use hushroom_cordn::chat::{calendar, polls, references};
use hushroom_cordn::codec::{EmojiMedia, Envelope, Imeta, SealedPayload};
use hushroom_cordn::contextvm::records::RecordFramer;
use hushroom_cordn::group_ref::GroupRef;
use hushroom_cordn::mls::codecs::{
    CordnGroup, ProcessOutcome, decode_key_package_bundle, decode_state_envelope,
    import_ts_mls_client_state,
};
use hushroom_cordn::mls::extensions::GroupMetadata;
use hushroom_cordn::mls::framing::{MlsMessage, PrivateMessage, PublicMessage, WireFormat};
use hushroom_cordn::mls::messages::{
    Commit, GroupInfo, GroupSecrets, MlsKeyPackage, Proposal, UpdatePath, Welcome,
};
use hushroom_cordn::mls::schedule::GroupContext;
use hushroom_cordn::mls::tls::{TlsEncode, TlsReader};
use hushroom_cordn::mls::tree::{LeafNode, RatchetTree};
use hushroom_cordn::mls::{generate_cordn_key_package, inspect_key_package, treekem};
use hushroom_cordn::nostr::event::NostrEvent;
use hushroom_cordn::nostr::{NostrKeys, bech32, nip19, nip44};
use hushroom_cordn::{links, md};
use serde_json::Value;

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path)
}

fn base64_fixture(name: &str) -> Vec<u8> {
    let text = std::fs::read_to_string(fixture(&format!("conformance/gen/{name}"))).expect(name);
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .expect(name)
}

/// Every hex field of every case in one of the MLS vector files.
fn vector_fields(file: &str, most_cases: usize) -> Vec<Vec<u8>> {
    let text = std::fs::read_to_string(fixture(&format!("mls/{file}"))).expect(file);
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
    let mut out = Vec::new();
    for case in cases.iter().take(most_cases) {
        for value in case.as_object().unwrap().values() {
            if let Some(bytes) = value.as_str().and_then(|s| hex::decode(s).ok())
                && !bytes.is_empty()
            {
                out.push(bytes);
            }
        }
    }
    out
}

/// Reads `bytes` as `T` and, when that works, writes it back out: a value
/// the reader let in must be one the writer can handle.
fn read_as<T: TlsEncode, E>(
    bytes: &[u8],
    read: impl Fn(&mut TlsReader<'_>) -> Result<T, E>,
) -> Option<T> {
    let value = read(&mut TlsReader::new(bytes)).ok()?;
    let _ = value.to_tls_bytes();
    Some(value)
}

/// Everything that can be asked of a tree somebody sent, the way joining a
/// group asks it.
fn walk_tree(tree: &RatchetTree) {
    let _ = tree.to_tls_bytes();
    let _ = tree.tree_hash();
    let _ = treekem::parent_hash_fault(tree);
    let _ = tree.parent_node_indices();
    for leaf in 0..tree.leaf_count.min(24) {
        let _ = tree.get_leaf(leaf);
        let _ = tree.filtered_direct_path(leaf);
        let _ = treekem::sibling_hashes(tree, leaf);
    }
    for node in 0..(tree.leaf_count * 2).min(48) {
        let _ = tree.resolution(node);
        let _ = tree.parent_hash_of(node);
    }
}

/// The bytes as each kind of MLS structure in turn. None of the readers may
/// panic on any input, whatever it was meant to be.
fn read_every_way(bytes: &[u8]) {
    if let Some(message) = read_as(bytes, MlsMessage::decode_tls) {
        let payload = &message.payload;
        match message.wire_format {
            WireFormat::PublicMessage => drop(read_as(payload, PublicMessage::decode_tls)),
            WireFormat::PrivateMessage => drop(read_as(payload, PrivateMessage::decode_tls)),
            WireFormat::Welcome => drop(read_as(payload, Welcome::decode_tls)),
            WireFormat::GroupInfo => drop(read_as(payload, GroupInfo::decode_tls)),
            WireFormat::KeyPackage => drop(read_as(payload, MlsKeyPackage::decode_tls)),
        }
    }
    let _ = CordnGroup::message_header(bytes);
    let _ = read_as(bytes, PublicMessage::decode_tls);
    let _ = read_as(bytes, PrivateMessage::decode_tls);
    let _ = read_as(bytes, Welcome::decode_tls);
    let _ = read_as(bytes, GroupInfo::decode_tls);
    let _ = read_as(bytes, GroupSecrets::decode_tls);
    let _ = read_as(bytes, GroupContext::decode_tls);
    let _ = read_as(bytes, Commit::decode_tls);
    let _ = read_as(bytes, UpdatePath::decode_tls);
    let _ = read_as(bytes, Proposal::decode_tls);
    if let Some(leaf) = read_as(bytes, LeafNode::decode_tls) {
        let _ = leaf.verify_signature(None, None);
        let _ = leaf.verify_signature(Some(b"group"), Some(3));
    }
    if let Some(key_package) = read_as(bytes, MlsKeyPackage::decode_tls) {
        let _ = key_package.reference();
        let _ = key_package.is_last_resort();
    }
    let _ = inspect_key_package(bytes);
    if let Some(tree) = read_as(bytes, RatchetTree::decode_tls) {
        walk_tree(&tree);
    }
    let _ = GroupMetadata::decode(bytes);
}

#[test]
fn no_mls_structure_panics_its_reader() {
    let mut inputs = vector_fields("messages.json", 40);
    inputs.extend(vector_fields("tree-validation.json", 12));
    inputs.extend(vector_fields("tree-operations.json", 12));
    inputs.extend(vector_fields("welcome.json", 6));
    for name in ["bob-kp.bin", "bob-lastresort-kp.bin", "far-new-kp.bin"] {
        inputs.push(std::fs::read(fixture(&format!("conformance/gen/{name}"))).expect(name));
    }
    for name in [
        "commit-add.b64",
        "commit-meta.b64",
        "commit-remove.b64",
        "app-1.b64",
        "far-welcome.b64",
    ] {
        inputs.push(base64_fixture(name));
    }
    let metadata = GroupMetadata {
        name: "Mushroom house".into(),
        description: Some("where the quiet ones meet".into()),
        admin_pubkeys: vec!["aa".repeat(32), "bb".repeat(32)],
        ..Default::default()
    };
    inputs.push(metadata.encode().unwrap());
    mutate::fuzz("mls structures", &inputs, 60_000, |bytes, _| {
        read_every_way(bytes)
    });
}

/// An admin, a member they added, and a third person's key package. The
/// two groups are at epoch 1.
struct Room {
    admin: CordnGroup,
    member: CordnGroup,
    welcome: Vec<u8>,
    member_key_package: Vec<u8>,
    member_bundle: Vec<u8>,
    newcomer_key_package: Vec<u8>,
}

fn room() -> Room {
    let admin_pk = "aa".repeat(32);
    let member = generate_cordn_key_package(&"bb".repeat(32), false).unwrap();
    let newcomer = generate_cordn_key_package(&"cc".repeat(32), false).unwrap();
    let mut admin = CordnGroup::create(
        "fuzz-gid",
        &admin_pk,
        Some(&GroupMetadata {
            name: "Room".into(),
            admin_pubkeys: vec![admin_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();
    let add = admin.commit_add_members(&[&member.kp_bytes]).unwrap();
    let welcome = add.welcome_bytes.clone().unwrap();
    let joined =
        CordnGroup::join_from_welcome(&welcome, &member.kp_bytes, &member.bundle_bytes).unwrap();
    Room {
        admin,
        member: joined,
        welcome,
        member_key_package: member.kp_bytes.clone(),
        member_bundle: member.bundle_bytes.clone(),
        newcomer_key_package: newcomer.kp_bytes.clone(),
    }
}

/// Where a damaged copy parts from the real bytes, for the failure message.
fn difference(real: &[u8], damaged: &[u8]) -> String {
    let same = real.iter().zip(damaged).take_while(|(a, b)| a == b).count();
    format!(
        "{} bytes against the real {}, the same for the first {same}",
        damaged.len(),
        real.len()
    )
}

fn accepted(outcome: &ProcessOutcome) -> bool {
    !matches!(
        outcome,
        ProcessOutcome::Failed(_)
            | ProcessOutcome::Rejected { .. }
            | ProcessOutcome::SiblingSend { .. }
    )
}

/// Messages the admin really sent, each damaged and handed to the member.
/// The member may refuse; it may not panic, and a refusal may not cost it
/// the real message. Whoever can post to a group's stream can send such
/// bytes, so a damaged copy that spoils the real one would let them cut a
/// member off.
#[test]
fn a_damaged_message_is_refused_and_the_real_one_still_read() {
    let room = room();
    let renamed = GroupMetadata {
        name: "Room, renamed".into(),
        admin_pubkeys: vec!["aa".repeat(32)],
        ..Default::default()
    };
    let real: Vec<Vec<u8>> = vec![
        room.admin
            .clone()
            .encrypt_application(b"hello from the admin", b"")
            .unwrap(),
        room.admin
            .clone()
            .encrypt_application(&[0x5a; 900], b"aad")
            .unwrap(),
        room.admin
            .clone()
            .commit_self_update()
            .unwrap()
            .framed_commit_bytes
            .clone(),
        room.admin
            .clone()
            .commit_metadata(&renamed)
            .unwrap()
            .framed_commit_bytes
            .clone(),
        room.admin
            .clone()
            .commit_add_members(&[&room.newcomer_key_package])
            .unwrap()
            .framed_commit_bytes
            .clone(),
        room.admin
            .clone()
            .commit_remove_member(room.member.own_leaf_index())
            .unwrap()
            .framed_commit_bytes
            .clone(),
    ];
    for (i, message) in real.iter().enumerate() {
        let outcome = room.member.clone().process_with_admin_policy(message);
        assert!(
            accepted(&outcome),
            "real message {i} was not read: {outcome:?}"
        );
    }

    let mut let_in = Vec::new();
    mutate::fuzz("incoming messages", &real, 6_000, |bytes, which| {
        let mut member = room.member.clone();
        let outcome = member.process_with_admin_policy(bytes);
        // The real messages share their first bytes, so the head of one on
        // the tail of another is now and then a third, whole and real.
        if real.iter().any(|message| message.as_slice() == bytes) {
            return;
        }
        if accepted(&outcome) {
            let_in.push((which, difference(&real[which], bytes), hex::encode(bytes)));
            return;
        }
        let after = member.process_with_admin_policy(&real[which]);
        assert!(
            accepted(&after),
            "after a damaged copy was refused, real message {which} is no longer read: {after:?}"
        );
    });
    assert!(
        let_in.is_empty(),
        "{} damaged messages were read as real ones, the first few: {:#?}",
        let_in.len(),
        let_in.iter().take(8).collect::<Vec<_>>()
    );
}

/// A damaged invitation, key package or private half is refused, not
/// joined and not a panic.
#[test]
fn a_damaged_welcome_is_refused() {
    let room = room();
    let mut inputs = vec![room.welcome.clone(), base64_fixture("far-welcome.b64")];
    inputs.extend(vector_fields("welcome.json", 4));
    let mut joined = Vec::new();
    mutate::fuzz("welcomes", &inputs, 4_000, |bytes, _| {
        if bytes == room.welcome.as_slice() {
            return;
        }
        if let Ok(group) =
            CordnGroup::join_from_welcome(bytes, &room.member_key_package, &room.member_bundle)
        {
            let _ = group.members();
            let _ = group.snapshot();
            joined.push((difference(&room.welcome, bytes), hex::encode(bytes)));
        }
    });
    assert!(
        joined.is_empty(),
        "{} damaged welcomes were joined, the first few: {:#?}",
        joined.len(),
        joined.iter().take(4).collect::<Vec<_>>()
    );

    let halves = vec![room.member_key_package.clone(), room.member_bundle.clone()];
    mutate::fuzz("key package halves", &halves, 4_000, |bytes, which| {
        let (key_package, bundle) = if which == 0 {
            (bytes, room.member_bundle.as_slice())
        } else {
            (room.member_key_package.as_slice(), bytes)
        };
        let _ = decode_key_package_bundle(key_package, bundle);
        if let Ok(group) = CordnGroup::join_from_welcome(&room.welcome, key_package, bundle) {
            let _ = group.members();
        }
    });
}

/// Saved group state, as a backup file or the local database hands it
/// back. A damaged copy may fail to load; one that loads must be usable
/// without a panic.
#[test]
fn damaged_saved_state_is_refused_or_usable() {
    let room = room();
    let mut inputs = vec![
        room.member.snapshot().unwrap(),
        room.admin.snapshot().unwrap(),
    ];
    for name in [
        "alice-state-e0.b64",
        "alice-state-e2.b64",
        "alice-state-e3.b64",
        "bob-state-e1.b64",
        "bob-state-e2b.b64",
        "far-alice-state-e3.b64",
    ] {
        inputs.push(base64_fixture(name));
    }
    let message = room
        .admin
        .clone()
        .encrypt_application(b"hello", b"")
        .unwrap();
    let commit = room
        .admin
        .clone()
        .commit_self_update()
        .unwrap()
        .framed_commit_bytes
        .clone();
    mutate::fuzz("saved state", &inputs, 6_000, |bytes, _| {
        let _ = decode_state_envelope(bytes);
        let _ = import_ts_mls_client_state(bytes, &Default::default());
        let restored = CordnGroup::restore_snapshot(bytes)
            .or_else(|_| CordnGroup::from_ts_mls_client_state(bytes, &BTreeMap::new()));
        let Ok(mut group) = restored else { return };
        let _ = group.gid();
        let _ = group.epoch();
        let _ = group.members();
        let _ = group.metadata();
        let _ = group.read_metadata();
        let _ = group.snapshot();
        let _ = group.ts_mls_client_state();
        let _ = group.exporter_group_payload();
        let _ = group.former_group_payload_keys();
        let _ = group.clone().process_with_admin_policy(&message);
        let _ = group.clone().process_with_admin_policy(&commit);
        let _ = group.clone().encrypt_application(b"reply", b"");
        let _ = group.clone().commit_self_update();
        let _ = group.commit_remove_member(1);
    });
}

fn text_inputs(texts: &[String]) -> Vec<Vec<u8>> {
    texts.iter().map(|t| t.clone().into_bytes()).collect()
}

/// Links, group references and Nostr identifiers: text other people write
/// and this client reads out of messages, invitations and the clipboard.
#[test]
fn no_link_or_identifier_panics_its_reader() {
    let keys = NostrKeys::generate();
    let npub = keys.npub();
    let relay = "wss://relay.example.com".to_string();
    let bare = GroupRef::bare("0123456789abcdef0123456789abcdef")
        .encode()
        .unwrap();
    let full = GroupRef::new(
        "0123456789abcdef0123456789abcdef",
        Some(keys.public_key_hex().to_string()),
        vec![relay.clone(), "wss://second.example.org/path".into()],
    )
    .encode()
    .unwrap();
    let note = nip19::encode_note(&"ab".repeat(32)).unwrap();
    let texts = vec![
        bare.clone(),
        full.clone(),
        npub.clone(),
        note.clone(),
        bech32::encode_nsec(&[7; 32]),
        format!("nostr:{npub}"),
        keys.public_key_hex().to_string(),
        format!("hushroom:{full}"),
        format!("umbra:{bare}"),
        format!("https://cordn.net/app/#{full}?m=TXVzaHJvb20"),
        format!(
            "https://staircase.chat/app/#/chat/{full}/e/{}",
            "a".repeat(64)
        ),
        format!(
            "https://staircase.chat/app/#/chat/coordinators?c={npub}&label=Relay%20Tools%20%26%20Friends"
        ),
        format!("https://staircase.chat/app/#/p/{npub}"),
        format!("come and join {full} tonight, {npub} will be there"),
        "https://other.example/invite/abc?x=%zz&y=%e2%82".to_string(),
    ];
    mutate::fuzz(
        "links and identifiers",
        &text_inputs(&texts),
        60_000,
        |bytes, _| {
            let text = String::from_utf8_lossy(bytes);
            let _ = GroupRef::decode(&text);
            let _ = links::parse(&text);
            let _ = links::parse_user_target(&text);
            let _ = links::parse_coordinator_target(&text);
            let _ = links::percent_decode(&text);
            let _ = bech32::decode_bytes(&text);
            let _ = bech32::decode_npub_to_hex(&text);
            let _ = bech32::decode_nsec_to_bytes(&text);
            let _ = nip19::decode_note(&text);
            let _ = nip19::parse_pubkey_or_nprofile(&text);
            let _ = nip19::parse_user_target(&text);
            let _ = md::decode_connection_string(&text);
            let _ = NostrKeys::parse_secret(&text);
        },
    );
}

/// Tags as text, one tag a line and one field a tab stop, so the byte
/// changes reach the tag readers as missing, doubled and garbled fields.
fn tags_of(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect()
}

/// Events, envelopes and their tags: what relays, the coordinator and the
/// other members of a group send. The member-written parts arrive inside
/// messages that are properly signed and encrypted, so every member of a
/// group can send any of this.
#[test]
fn no_event_or_envelope_panics_its_reader() {
    let keys = NostrKeys::generate();
    let peer = NostrKeys::generate();
    let tags = vec![
        vec![
            "e".to_string(),
            "ab".repeat(32),
            "".to_string(),
            "reply".to_string(),
        ],
        vec!["p".to_string(), peer.public_key_hex().to_string()],
        vec![
            "emoji".to_string(),
            "shroom".to_string(),
            "https://example.com/s.png".to_string(),
        ],
    ];
    let event =
        NostrEvent::build_signed(&keys, 1_765_000_000, 1, tags.clone(), "hello :shroom:").unwrap();
    let envelope = Envelope::build(
        keys.public_key_hex(),
        9,
        tags.clone(),
        "hello",
        1_765_000_000,
    );
    let conversation = nip44::conversation_key(&[9; 32], peer.public_key_bytes()).unwrap();
    let sealed_text = nip44::encrypt("a private note", &conversation).unwrap();
    let key = [3u8; 32];
    let sealed = SealedPayload::seal_with_nonce(&key, &[0, 1, 0, 2, 9, 9, 9], &[5; 12]).unwrap();
    let plain = base64::engine::general_purpose::STANDARD.encode([0u8, 1, 0, 2, 9, 9, 9]);

    let json_like = text_inputs(&[
        event.serialize_canonical_json(),
        String::from_utf8(envelope.encode()).unwrap(),
        sealed_text.clone(),
        sealed.clone(),
        plain,
    ]);
    mutate::fuzz("events and envelopes", &json_like, 40_000, |bytes, _| {
        let text = String::from_utf8_lossy(bytes);
        let _ = NostrEvent::parse_unverified(&text);
        let _ = NostrEvent::parse_and_verify(&text);
        let _ = Envelope::decode(bytes);
        let _ = nip44::decrypt(&text, &conversation);
        let _ = keys.nip44_decrypt(peer.public_key_bytes(), &text);
        let _ = SealedPayload::unseal(&key, &text);
    });

    let tag_texts = text_inputs(&[
        "imeta\turl https://example.com/a.png\tm image/png\tfilename a.png\tdim 640x480\tsize 1234\tx abcdef\twaveform 0.1,0.5,1".to_string(),
        "e\tabababab\t\treply\np\tcdcdcdcd\nq\tefefefef".to_string(),
        "emoji\tshroom\thttps://example.com/s.png\tx 1234".to_string(),
        "poll_option\t0\tyes\npoll_option\t1\tno\nvalue_maximum\t1\nclosed_at\t1765000000".to_string(),
        "response\t0\ne\tabababab\nk\t1068".to_string(),
        // A timed calendar event, a whole-day one, an answer and a
        // cancellation.
        format!(
            "d\t{d}\ntitle\tMeetup\nstart\t1798761600\nend\t1798768800\nD\t20818\nstart_tzid\tEurope/Lisbon\nlocation\tThe usual place\nr\thttps://example.com/meetup\nalt\tCalendar event: Meetup",
            d = "0123456789abcdef".repeat(2)
        ),
        "d\ttrip\ntitle\tTrip\nstart\t2026-12-30\nend\t2027-01-03\nimage\thttps://example.com/t.png\nsummary\tPack light".to_string(),
        format!(
            "a\t31923:{author}:trip\ne\t{id}\t\t{author}\nd\trsvp-trip\nstatus\taccepted\np\t{author}\nalt\tRSVP: Going",
            author = "ab".repeat(32),
            id = "cd".repeat(32)
        ),
        format!(
            "a\t31922:{author}:trip\ne\t{id}\nk\t31922\nalt\tCalendar event cancelled",
            author = "ab".repeat(32),
            id = "cd".repeat(32)
        ),
    ]);
    mutate::fuzz("tags", &tag_texts, 40_000, |bytes, _| {
        let text = String::from_utf8_lossy(bytes);
        let tags = tags_of(&text);
        for tag in &tags {
            let _ = Imeta::parse(tag);
            let _ = EmojiMedia::parse(tag);
        }
        let content = tags
            .first()
            .and_then(|t| t.get(1))
            .cloned()
            .unwrap_or_default();
        let _ = references::parse_thread(&tags);
        let _ = references::parse_mentions(&tags, &content);
        for kind in [5, 7, 9, 1009, 1010, 1068, 1018, 9735, 40_000] {
            let _ = references::parse_reaction(kind, &content, &tags);
            let _ = references::parse_edit(kind, &content, &tags);
            let _ = references::parse_delete(kind, &tags);
            let _ = references::parse_pin(kind, &tags);
            let _ = polls::parse_response(kind, &tags);
        }
        for kind in [5, 31_922, 31_923, 31_925, 40_000] {
            // An event this reader takes is one the writer would send.
            if let Some(event) = calendar::parse_event(kind, &content, &tags) {
                assert!(!event.title.is_empty() && !event.d.is_empty());
                let _ = event.last_date();
                let _ = event.all_day_dates();
            }
            let _ = calendar::parse_rsvp(kind, &tags);
            let _ = calendar::parse_cancellation(kind, &tags);
        }
        for tag in &tags {
            for field in tag {
                let _ = calendar::parse_coordinate(field);
                let _ = calendar::is_http_url(field);
                if let Some(days) = calendar::date_to_days(field) {
                    assert_eq!(calendar::days_to_date(days), *field);
                }
            }
        }
    });
}

/// A subscription's text, cut into chunks anywhere and damaged: the reader
/// that puts records back together must hand over values or nothing.
#[test]
fn no_stream_of_chunks_panics_the_record_reader() {
    let texts = text_inputs(&[
        "{\"group_id\":\"g\",\"cursor\":12,\"message_64\":\"AAEC\"}\n{\"group_id\":\"h\",\"cursor\":13,\"message_64\":\"AAED\"}\n".to_string(),
        "{\"a\":{\"b\":[1,2,{\"c\":\"\\n\\u00e9\"}]}}".to_string(),
        "[1,2,3]\n\n  \n{\"x\":\"é\u{1F344}\"}\n".to_string(),
    ]);
    let mut cuts = mutate::Rng::new(7);
    mutate::fuzz("record chunks", &texts, 40_000, |bytes, _| {
        let text = String::from_utf8_lossy(bytes);
        let mut framer = RecordFramer::default();
        let mut rest: &str = &text;
        while !rest.is_empty() {
            let mut at = 1 + cuts.below(rest.len().min(40));
            while !rest.is_char_boundary(at) {
                at += 1;
            }
            let (chunk, tail) = rest.split_at(at);
            let _ = framer.push(chunk);
            rest = tail;
        }
    });
}

/// The documents another device of the account publishes (Cordn
/// multi-device 4), fetched from a server: their JSON, the group state one
/// carries, and the tip's tags that list them.
#[test]
fn no_multi_device_document_panics_its_reader() {
    let room = room();
    let state = room.member.ts_mls_client_state().unwrap();
    let group = md::Document::Group(md::GroupDocument::new(
        "fuzz-gid",
        &"dd".repeat(32),
        vec!["wss://relay.example.com".into()],
        &state,
        42,
        Some("ab".repeat(32)),
        1_700_000_000_000,
    ));
    let meta = r#"{"schemaVersion":1,"type":"meta","issuedAt":1,"removed":[{"gid":"g","epoch":3}],"lastResortKeyPackage":{"keyPackage":"AAA=","privateKeyPackage":"AAA=","coordinators":["dd"]}}"#;
    let tip = format!(
        "x\t{a}\tgroup\tfuzz-gid\nx\t{a}\tmeta\ndek\t{d}\nserver\thttps://blossom.example.com",
        a = "ab".repeat(32),
        d = "cd".repeat(32)
    );
    let texts = vec![group.to_json(), meta.to_string(), tip];
    mutate::fuzz(
        "multi-device documents",
        &text_inputs(&texts),
        20_000,
        |bytes, _| {
            let text = String::from_utf8_lossy(bytes);
            if let Ok(md::Document::Group(doc)) = md::Document::parse(&text)
                && let Ok(state) = doc.client_state_bytes()
            {
                let _ = CordnGroup::from_ts_mls_client_state(&state, &BTreeMap::new());
            }
            let _ = md::TipContents::from_tags(&tags_of(&text));
        },
    );
}
