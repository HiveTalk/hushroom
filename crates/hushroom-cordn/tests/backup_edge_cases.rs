//! Failure and edge paths of Cordn backup import: malformed files, newer schemas,
//! tampered or mis-keyed envelopes, and the passphrase round trip.

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hushroom_cordn::codec::backup::{BackupCodec, BackupEnvelope, BackupLock};
use hushroom_cordn::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::runtime::{AccountRuntime, TransportOverride};
use serde_json::Value;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/backup")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn decode_rejects_files_that_are_not_cordn_backups() {
    for (text, why) in [
        ("not json at all", "File is not valid JSON"),
        ("[]", "Not a Cordn backup file"),
        ("{}", "Not a Cordn backup file"),
        (
            r#"{"manifest":{"magic":"something-else"}}"#,
            "Not a Cordn backup file",
        ),
    ] {
        let err = BackupCodec::decode(text).unwrap_err();
        assert_eq!(err.to_string(), why, "input: {text}");
    }
}

#[test]
fn decode_rejects_a_schema_newer_than_supported() {
    let mut doc: Value = serde_json::from_str(&fixture("cordn-web-plain.json")).unwrap();
    doc["manifest"]["schemaVersion"] = 99.into();
    let err = BackupCodec::decode(&doc.to_string()).unwrap_err();
    assert!(
        err.to_string().contains("newer than this client supports"),
        "{err}"
    );
}

#[test]
fn plain_files_are_not_reported_as_locked() {
    assert_eq!(
        BackupEnvelope::lock_kind(&fixture("cordn-web-plain.json")),
        BackupLock::None
    );
    assert!(!BackupEnvelope::is_encrypted("garbage"));
}

#[test]
fn passphrase_round_trip_rejects_wrong_passphrase_and_tampering() {
    let plain =
        BackupCodec::encode(&BackupCodec::decode(&fixture("cordn-web-plain.json")).unwrap())
            .unwrap();
    let sealed = BackupEnvelope::seal_with_passphrase(&plain, "s3cret pass").unwrap();
    assert_eq!(BackupEnvelope::lock_kind(&sealed), BackupLock::Passphrase);
    assert!(
        !sealed.contains("welcome"),
        "ciphertext must not leak content"
    );
    assert_eq!(
        BackupEnvelope::open_with_passphrase(&sealed, "s3cret pass").unwrap(),
        plain
    );
    assert!(BackupEnvelope::open_with_passphrase(&sealed, "S3cret pass").is_err());

    // Flip a bit in the ciphertext: AES-GCM must refuse it rather than return garbage.
    let mut env: Value = serde_json::from_str(&sealed).unwrap();
    let mut bytes = B64.decode(env["ciphertext"].as_str().unwrap()).unwrap();
    bytes[0] ^= 0x01;
    env["ciphertext"] = B64.encode(bytes).into();
    let err = BackupEnvelope::open_with_passphrase(&env.to_string(), "s3cret pass").unwrap_err();
    assert_eq!(err.to_string(), "Wrong passphrase or corrupted backup");

    // Truncated envelope is not valid JSON.
    assert!(
        BackupEnvelope::open_with_passphrase(&sealed[..sealed.len() / 2], "s3cret pass").is_err()
    );
}

#[test]
fn nip44_lock_opens_only_with_the_matching_key_and_not_by_passphrase() {
    let plain = fixture("cordn-web-plain.json");
    let owner = NostrKeys::generate();
    let other = NostrKeys::generate();
    let sealed = BackupEnvelope::seal_with_signer(&plain, &owner, owner.public_key_hex()).unwrap();
    assert!(BackupEnvelope::open_with_signer(&sealed, &other).is_err());
    assert_eq!(
        BackupEnvelope::open_with_signer(&sealed, &owner).unwrap(),
        plain
    );
    let err = BackupEnvelope::open_with_passphrase(&sealed, "anything").unwrap_err();
    assert!(err.to_string().contains("Unsupported encryption"), "{err}");
}

/// A signed-in account with a coordinator and one group holding `texts`.
async fn account_with_group(
    relay: &Arc<InMemoryRelay>,
    coord_pk: &str,
    dir: &std::path::Path,
    texts: &[&str],
) -> (Arc<AccountRuntime>, String) {
    let rt = AccountRuntime::create_identity(
        dir,
        Some("Alice"),
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    rt.add_coordinator(coord_pk, Some("Local Fake"), vec![], true)
        .unwrap();
    rt.reconcile_key_packages(coord_pk).await.unwrap();
    let group = rt
        .create_group(Some(coord_pk), "Backup Room", "", vec![], None)
        .await
        .unwrap();
    for text in texts {
        rt.send_text(&group.gid, text, None).await.unwrap();
    }
    (rt, group.gid)
}

#[tokio::test]
async fn export_without_messages_restores_groups_but_no_history() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, gid) =
        account_with_group(&relay, &coord_pk, dir.path(), &["secret one", "secret two"]).await;
    assert_eq!(alice.store_messages(&gid).unwrap().len(), 2);

    let exported = alice.export_backup_json(None, false, "0.1.0-test").unwrap();
    assert!(
        !exported.contains("secret one"),
        "history must not be in the file"
    );
    let doc = BackupCodec::decode(&exported).unwrap();
    assert!(!doc.manifest.include_messages);
    assert_eq!(doc.groups.len(), 1);
    assert!(doc.groups[0].messages.is_empty());

    let restore_dir = tempfile::tempdir().unwrap();
    let restored = AccountRuntime::restore_backup(
        restore_dir.path(),
        &exported,
        None,
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    assert_eq!(restored.pubkey_hex(), alice.pubkey_hex());
    assert!(
        restored.store_group(&gid).unwrap().is_some(),
        "the group itself is restored"
    );
    assert!(restored.store_messages(&gid).unwrap().is_empty());
}

#[tokio::test]
async fn merging_into_a_profile_with_other_data_adds_and_keeps_both() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, gid) = account_with_group(&relay, &coord_pk, dir.path(), &["first"]).await;

    // A second device is restored from today's backup, then diverges locally.
    let early = alice
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let device_dir = tempfile::tempdir().unwrap();
    let device = AccountRuntime::restore_backup(
        device_dir.path(),
        &early,
        Some("pw"),
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    device.reconcile_key_packages(&coord_pk).await.unwrap();
    let local = device
        .create_group(Some(&coord_pk), "Device Only", "", vec![], None)
        .await
        .unwrap();
    device
        .send_text(&local.gid, "only on the device", None)
        .await
        .unwrap();

    // Meanwhile the original keeps chatting, and a later backup captures it.
    alice.send_text(&gid, "second", None).await.unwrap();
    let late = alice
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();

    let stats = device.merge_backup_json(&late, Some("pw")).await.unwrap();
    assert!(stats.messages >= 1);

    let shared: Vec<String> = device
        .store_messages(&gid)
        .unwrap()
        .into_iter()
        .map(|m| m.content)
        .collect();
    assert!(
        shared.contains(&"first".to_owned()) && shared.contains(&"second".to_owned()),
        "{shared:?}"
    );
    assert_eq!(
        shared.iter().filter(|c| *c == "first").count(),
        1,
        "no duplicates: {shared:?}"
    );
    assert!(
        device
            .store_messages(&local.gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "only on the device"),
        "the device's own group survives the merge"
    );
    assert!(device.store_group(&local.gid).unwrap().is_some());
}

#[tokio::test]
async fn an_older_backup_does_not_take_a_group_back() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, gid) = account_with_group(&relay, &coord_pk, dir.path(), &["first"]).await;
    let early = alice
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let before = alice.store_group(&gid).unwrap().unwrap();

    // The group moves on: a change of its name is a commit, and a new epoch.
    alice
        .update_group_metadata(&gid, Some("Renamed Room"), None)
        .await
        .unwrap();
    alice
        .send_text(&gid, "after the change", None)
        .await
        .unwrap();
    let ahead = alice.store_group(&gid).unwrap().unwrap();
    assert!(ahead.epoch > before.epoch);

    // Yesterday's backup, merged for the messages it might hold, leaves the
    // group where it is: its keys, its place in the stream and its name.
    alice.merge_backup_json(&early, Some("pw")).await.unwrap();
    let kept = alice.store_group(&gid).unwrap().unwrap();
    assert_eq!(kept.epoch, ahead.epoch);
    assert_eq!(kept.fetch_cursor, ahead.fetch_cursor);
    assert_eq!(kept.state_bytes, ahead.state_bytes);
    assert_eq!(kept.metadata.unwrap().name, "Renamed Room");
    // And it still works: with the older keys this would be sealed for an
    // epoch the group has left.
    alice.send_text(&gid, "still here", None).await.unwrap();
    alice.catch_up_group(&gid).await.unwrap();
    let texts: Vec<String> = alice
        .store_messages(&gid)
        .unwrap()
        .into_iter()
        .map(|m| m.content)
        .collect();
    for text in ["first", "after the change", "still here"] {
        assert!(texts.contains(&text.to_owned()), "{text} in {texts:?}");
    }

    // The other way round is taken: a device restored from the early backup
    // is brought to the later epoch by a later one.
    let late = alice
        .export_backup_json(Some("pw"), true, "0.1.0-test")
        .unwrap();
    let device_dir = tempfile::tempdir().unwrap();
    let device = AccountRuntime::restore_backup(
        device_dir.path(),
        &early,
        Some("pw"),
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    assert_eq!(
        device.store_group(&gid).unwrap().unwrap().epoch,
        before.epoch
    );
    device.merge_backup_json(&late, Some("pw")).await.unwrap();
    let brought = device.store_group(&gid).unwrap().unwrap();
    assert_eq!(brought.epoch, ahead.epoch);
    assert_eq!(brought.metadata.unwrap().name, "Renamed Room");
}

#[tokio::test]
async fn a_secret_key_given_at_restore_has_to_be_the_backups_own() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, _) = account_with_group(&relay, &coord_pk, dir.path(), &["hello"]).await;
    let exported = alice.export_backup_json(None, true, "0.1.0-test").unwrap();

    let restore_dir = tempfile::tempdir().unwrap();
    let stranger = NostrKeys::generate().nsec();
    let refused = AccountRuntime::restore_backup(
        restore_dir.path(),
        &exported,
        None,
        Some(&stranger),
        TransportOverride::Fixed(relay.clone()),
    );
    let why = match refused {
        Ok(_) => panic!("another identity's key must not restore this backup"),
        Err(error) => error.to_string(),
    };
    assert!(why.contains("another identity"), "{why}");
}

#[tokio::test]
async fn merging_a_backup_keeps_what_was_set_on_this_device() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, _) = account_with_group(&relay, &coord_pk, dir.path(), &["hello"]).await;
    let old = alice.export_backup_json(None, true, "0.1.0-test").unwrap();

    // Since that backup, on this device: the coordinator got another name
    // and other relays, and pairing with other devices was turned off.
    alice
        .add_coordinator(
            &coord_pk,
            Some("My name for it"),
            vec!["wss://relay.example".into()],
            true,
        )
        .unwrap();
    alice.disable_multi_device().unwrap();
    let set_here = alice.store_coordinators().unwrap();

    // The backup also names a coordinator this device does not hold, as its
    // default, and a pairing.
    let other_pk = NostrKeys::generate().public_key_hex().to_string();
    let mut doc: Value = serde_json::from_str(&old).unwrap();
    let mut other = doc["coordinators"][0].clone();
    other["pubkey"] = other_pk.clone().into();
    other["label"] = "From the backup".into();
    other["isDefault"] = true.into();
    doc["coordinators"].as_array_mut().unwrap().push(other);
    doc["staircase"]["multiDevice"] = serde_json::json!({
        "connection": "",
        "blossomServers": ["https://blossom.example"],
    });
    let stats = alice
        .merge_backup_json(&doc.to_string(), None)
        .await
        .unwrap();
    assert_eq!(stats.coordinators, 1, "only the one that was not held");

    let now = alice.store_coordinators().unwrap();
    for held in &set_here {
        let after = now.iter().find(|c| c.pubkey == held.pubkey).unwrap();
        assert_eq!(after.label, held.label);
        assert_eq!(after.relays, held.relays);
        assert_eq!(after.relays_pinned, held.relays_pinned);
        assert_eq!(after.is_default, held.is_default);
    }
    let mine = now.iter().find(|c| c.pubkey == coord_pk).unwrap();
    assert_eq!(mine.label, "My name for it");
    assert!(mine.is_default);
    let added = now.iter().find(|c| c.pubkey == other_pk).unwrap();
    assert_eq!(added.label, "From the backup");
    assert!(!added.is_default, "this device's default stays the default");

    let pairing = alice.md_config().unwrap();
    assert!(!pairing.enabled, "turned off here, it stays off");
    assert!(pairing.servers.is_empty());
}

#[tokio::test]
async fn a_backup_with_a_group_that_cannot_be_read_changes_nothing() {
    let relay = Arc::new(InMemoryRelay::new());
    let coord = FakeCordnServer::start(relay.clone());
    let coord_pk = coord.keys.public_key_hex().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (alice, gid) = account_with_group(&relay, &coord_pk, dir.path(), &["first"]).await;

    // A second device restored from today's backup.
    let early = alice.export_backup_json(None, true, "0.1.0-test").unwrap();
    let device_dir = tempfile::tempdir().unwrap();
    let device = AccountRuntime::restore_backup(
        device_dir.path(),
        &early,
        None,
        None,
        TransportOverride::Fixed(relay.clone()),
    )
    .unwrap();
    let before = (
        device.store_coordinators().unwrap().len(),
        device.store_messages(&gid).unwrap().len(),
    );

    // A later backup holds a new message, a new coordinator, and after
    // them a group whose state is not one.
    alice.send_text(&gid, "second", None).await.unwrap();
    let late = alice.export_backup_json(None, true, "0.1.0-test").unwrap();
    let mut doc: Value = serde_json::from_str(&late).unwrap();
    let mut other = doc["coordinators"][0].clone();
    other["pubkey"] = NostrKeys::generate().public_key_hex().into();
    doc["coordinators"].as_array_mut().unwrap().push(other);
    let mut broken = doc["groups"][0].clone();
    broken["id"] = "ff".repeat(32).into();
    broken["stateBase64"] = B64.encode(b"not a group's state").into();
    doc["groups"].as_array_mut().unwrap().push(broken);

    let refused = device
        .merge_backup_json(&doc.to_string(), None)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("restore group"), "{refused}");
    let after = (
        device.store_coordinators().unwrap().len(),
        device.store_messages(&gid).unwrap().len(),
    );
    assert_eq!(after, before, "what came before the bad group is not kept");

    // Without the bad group the same backup is taken.
    doc["groups"].as_array_mut().unwrap().pop();
    let stats = device
        .merge_backup_json(&doc.to_string(), None)
        .await
        .unwrap();
    assert_eq!(stats.coordinators, 1);
    assert!(
        device
            .store_messages(&gid)
            .unwrap()
            .iter()
            .any(|m| m.content == "second")
    );
}
