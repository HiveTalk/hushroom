# A store from before sealed values were bound to their place

The old store code wrote this folder at commit `cd9e2f4`, before each
sealed value was bound to its table, column and row. At that commit every
sealed value was the nonce and then the AES-256-GCM ciphertext, with no
associated data. `tests/store_upgrade.rs` opens a copy of it and checks
that everything reads back, and that the first start seals every value
again in the bound form.

- `hushroom.sqlite3`: the database, closed cleanly, so it has no `-wal` file.
- `master-key.bin`: the store's `master.key`, 32 plain bytes, as a build
  with no device key leaves it. It is renamed because `.gitignore` ignores
  `*.key`; the test copies it back under its real name. **It is a test key
  and nothing else.**
- `media/4a42…c03d`: one cached media file, `the bytes of a picture`, named
  for its SHA-256.

## What is in it

| | |
|---|---|
| account | local, secret key `0707…07` (32 bytes of `0x07`) |
| groups | `group-a`, `group-b`, states `the state of group a` / `b` |
| messages | `event-a1`, `event-a2` (with a media key of `0x11` bytes) in `group-a`; `event-b1` in `group-b` |
| outbound echo | `c2VhbGVkIGVjaG8=`, `on its way`, media key of `0x22` bytes |
| pending commit | `group-b` / `Y29tbWl0`: `before the commit`, `after the commit`, `what is owed` |
| key packages | `kp-1` (private `0x31` bytes), `kp-2` (`0x32`, last resort) |
| settings | Blossom and call servers, and `kp-1` left elsewhere on coordinator `c0…c0` |

## Making it again

Check out `cd9e2f4`, add the test below as `tests/make_store_fixture.rs`, and
run it with `FIXTURE_OUT` naming an empty folder. Then rename `master.key` to
`master-key.bin` and remove `master.key.lock`:

```
FIXTURE_OUT=$PWD/out cargo test -p hushroom-cordn --test make_store_fixture
```

```rust
use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::store::*;
use sha2::{Digest, Sha256};

#[test]
fn make_store_fixture() {
    let Ok(out) = std::env::var("FIXTURE_OUT") else {
        return;
    };
    let out = std::path::PathBuf::from(out);
    let _ = std::fs::remove_dir_all(&out);
    let store = CordnStore::open(&out).unwrap();
    let keys = NostrKeys::from_secret_bytes([7u8; 32]).unwrap();
    store.set_account(&keys, 1_700_000_000).unwrap();
    let coord = "c0".repeat(32);
    for (gid, state) in [
        ("group-a", b"the state of group a".to_vec()),
        ("group-b", b"the state of group b".to_vec()),
    ] {
        store
            .save_group(&GroupRecord {
                gid: gid.into(),
                coordinator_pubkey: coord.clone(),
                epoch: 3,
                last_cursor: 12,
                fetch_cursor: 12,
                join_epoch: 1,
                status: "active".into(),
                metadata: None,
                state_bytes: state.into(),
                created_at: 1_700_000_000,
                unread_count: 0,
                mention_count: 0,
                last_read_cursor: 12,
                member_count: 2,
                other_member: None,
                behind_cursor: None,
                branch: None,
            })
            .unwrap();
    }
    let msg = |gid: &str, cursor: i64, id: &str, content: &str, media: Option<Vec<u8>>| {
        MessageRecord {
            gid: gid.into(),
            cursor,
            event_id: id.into(),
            sender: "ab".repeat(32),
            kind: 9,
            created_at: 1_700_000_000 + cursor,
            at_ms: (1_700_000_000 + cursor) * 1000,
            direction: "in".into(),
            content: content.into(),
            tags: vec![vec!["e".into(), format!("tag of {id}")]],
            media_key: media,
        }
    };
    store
        .insert_messages(&[
            msg("group-a", 1, "event-a1", "hello from a", None),
            msg("group-a", 2, "event-a2", "a picture", Some(vec![0x11; 32])),
            msg("group-b", 1, "event-b1", "hello from b", None),
        ])
        .unwrap();
    store
        .record_outbound_echo(&OutboundEchoRecord {
            sealed_b64: "c2VhbGVkIGVjaG8=".into(),
            gid: "group-a".into(),
            event_id: "event-echo".into(),
            kind: 9,
            created_at: 1_700_000_100,
            content: "on its way".into(),
            tags: vec![vec!["p".into(), "cd".repeat(32)]],
            media_key: Some(vec![0x22; 32]),
        })
        .unwrap();
    store
        .save_pending_commit(&PendingCommitRecord {
            gid: "group-b".into(),
            sealed_b64: "Y29tbWl0".into(),
            pre_epoch: 3,
            pre_state: b"before the commit".to_vec(),
            post_state: b"after the commit".to_vec(),
            status: commit_status::PENDING.into(),
            landed_cursor: None,
            landed_at: None,
            followup: b"what is owed".to_vec(),
            created_at: 1_700_000_200,
        })
        .unwrap();
    for (kp_ref, private) in [("kp-1", [0x31u8; 32]), ("kp-2", [0x32u8; 32])] {
        store
            .save_key_package(&KeyPackageRecord {
                kp_ref: kp_ref.into(),
                coordinator_pubkey: coord.clone(),
                kp_bytes: kp_ref.as_bytes().to_vec(),
                priv_bytes: private.to_vec(),
                is_last_resort: kp_ref == "kp-2",
                consumed: false,
                created_at: 1_700_000_300,
            })
            .unwrap();
    }
    store
        .set_blossom_servers(&["https://blossom.example.com".into()])
        .unwrap();
    store
        .set_call_servers(&["https://calls.example.com".into()])
        .unwrap();
    store.set_key_package_left_elsewhere(&coord, "kp-1").unwrap();
    let picture = b"the bytes of a picture".to_vec();
    let hash = hex::encode(Sha256::digest(&picture));
    store.save_media_cache(&hash, &picture).unwrap();
}
```
