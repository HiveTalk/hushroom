//! A store under a device key, as the desktop program runs one. The device
//! key is one per process, so this file is one test that walks through its
//! states in order; the sealing itself is tested beside its code.

use hushroom_cordn::device_key::{self, DeviceKey, KeyStorage};
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::store::{CordnStore, StoreError, can_restore};

#[test]
fn a_store_follows_the_device_key_this_process_holds() {
    let keys = NostrKeys::generate();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Before a keychain is asked, a store is as it always was.
    let store = CordnStore::open(root).unwrap();
    store.set_account(&keys, 1_760_000_000).unwrap();
    drop(store);
    assert_eq!(device_key::key_storage(root), KeyStorage::File);
    assert!(can_restore(root));
    let plain = std::fs::read(root.join("master.key")).unwrap();
    assert_eq!(plain.len(), 32);

    // A keychain that gives no key leaves a plain store working and plain.
    device_key::install_refusal("no keychain here");
    assert!(can_restore(root));
    drop(CordnStore::open(root).unwrap());
    assert_eq!(std::fs::read(root.join("master.key")).unwrap(), plain);
    assert_eq!(device_key::locked_reason(root), None);

    // With a device key, opening the store seals its key, and what it sealed
    // before still opens.
    let first = DeviceKey::generate();
    device_key::install(first.clone());
    assert!(can_restore(root), "reading does not need the file sealed");
    assert_eq!(std::fs::read(root.join("master.key")).unwrap(), plain);
    let store = CordnStore::open(root).unwrap();
    assert_eq!(device_key::key_storage(root), KeyStorage::Keychain);
    let sealed = std::fs::read(root.join("master.key")).unwrap();
    assert!(!sealed.windows(32).any(|window| window == plain));
    let restored = store
        .load_account()
        .unwrap()
        .expect("the account is still there");
    assert_eq!(restored.public_key_hex(), keys.public_key_hex());
    drop(store);
    assert!(can_restore(root));
    assert_eq!(device_key::locked_reason(root), None);

    // A new store under a device key is sealed from its first write.
    let fresh = tempfile::tempdir().unwrap();
    drop(CordnStore::open(fresh.path()).unwrap());
    assert_eq!(device_key::key_storage(fresh.path()), KeyStorage::Keychain);

    // Another device's key opens nothing, says why, and changes nothing.
    device_key::install(DeviceKey::generate());
    assert!(!can_restore(root));
    let refused = CordnStore::open(root)
        .err()
        .expect("another key must not open the store");
    assert!(matches!(refused, StoreError::Locked(_)), "{refused}");
    assert!(
        device_key::locked_reason(root)
            .unwrap()
            .contains("another device")
    );
    assert_eq!(std::fs::read(root.join("master.key")).unwrap(), sealed);

    // Nor does a keychain that refuses, and its reason reaches the person.
    device_key::install_refusal("Keychain access was cancelled.");
    assert!(!can_restore(root));
    let refused = CordnStore::open(root)
        .err()
        .expect("no key must not open the store");
    assert!(
        refused
            .to_string()
            .contains("Keychain access was cancelled."),
        "{refused}"
    );
    assert_eq!(std::fs::read(root.join("master.key")).unwrap(), sealed);

    // The right key again opens it as before.
    device_key::install(first);
    assert!(can_restore(root));
    let store = CordnStore::open(root).unwrap();
    assert_eq!(
        store.load_account().unwrap().unwrap().public_key_hex(),
        keys.public_key_hex()
    );
}
