//! A `master.key` that is not the one the saved account was sealed with.
//!
//! Signing in writes the account under whatever key the store holds. Were a
//! key file put in the real one's place taken up, the saved account would
//! look like none at all, and the next sign-in would be sealed under a key
//! whoever placed the file knows.

use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::store::{self, CordnStore, StoreError, can_restore};

#[test]
fn a_key_file_put_in_the_real_ones_place_opens_nothing_and_is_not_taken_up() {
    let keys = NostrKeys::generate();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let key_file = root.join("master.key");

    let store = CordnStore::open(root).unwrap();
    store.set_account(&keys, 1_760_000_000).unwrap();
    drop(store);
    assert!(can_restore(root));
    assert_eq!(store::locked_reason(root), None);
    let real = std::fs::read(&key_file).unwrap();

    let placed = [0x42u8; 32];
    std::fs::write(&key_file, placed).unwrap();
    assert!(!can_restore(root));
    let reason = store::locked_reason(root).expect("the sign-in screen has something to say");
    assert!(
        reason.contains("not the one the account was saved with"),
        "{reason}"
    );
    let refused = CordnStore::open(root)
        .err()
        .expect("a key that does not open the account must not open the store");
    assert!(matches!(refused, StoreError::Locked(_)), "{refused}");
    assert_eq!(refused.to_string(), reason);
    assert!(reason.contains(&root.display().to_string()), "{reason}");
    assert_eq!(
        std::fs::read(&key_file).unwrap(),
        placed,
        "the file is left as it was found"
    );

    // With the real file back, the account is as it was.
    std::fs::write(&key_file, &real).unwrap();
    assert!(can_restore(root));
    assert_eq!(store::locked_reason(root), None);
    let restored = CordnStore::open(root)
        .unwrap()
        .load_account()
        .unwrap()
        .expect("the account is still there");
    assert_eq!(restored.public_key_hex(), keys.public_key_hex());
}

#[test]
fn a_store_that_holds_no_account_has_nothing_a_key_could_fail_to_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    drop(CordnStore::open(root).unwrap());
    std::fs::write(root.join("master.key"), [0x42u8; 32]).unwrap();
    assert_eq!(store::locked_reason(root), None);
    drop(CordnStore::open(root).unwrap());
}
