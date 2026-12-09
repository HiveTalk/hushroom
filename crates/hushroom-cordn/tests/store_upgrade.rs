//! A store written before each sealed value was bound to its place (its
//! table, column and row) still opens, and its first start binds them.
//!
//! The fixture was written by the store as it was before that change; see
//! `tests/fixtures/store-before-bound-values/README.md`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hushroom_cordn::nostr::NostrKeys;
use hushroom_cordn::store::{CordnStore, commit_status, locked_reason};
use rusqlite::Connection;

const MEDIA: &str = "4a42edeb02a1245fabf0553c44ff50b69f3a04054f7747516e90d3e31ea3c03d";

/// Every column that holds sealed values.
const SEALED: &[(&str, &str)] = &[
    ("accounts", "secret_enc"),
    ("groups", "state_enc"),
    ("messages", "content_enc"),
    ("messages", "tags_enc"),
    ("messages", "media_key_enc"),
    ("outbound_echoes", "content_enc"),
    ("outbound_echoes", "tags_enc"),
    ("outbound_echoes", "media_key_enc"),
    ("pending_commits", "pre_state_enc"),
    ("pending_commits", "post_state_enc"),
    ("pending_commits", "followup_enc"),
    ("key_packages", "priv_enc"),
    ("kv", "val_enc"),
];

/// A copy of the fixture's folder, as the store keeps it.
fn folder_from_before() -> tempfile::TempDir {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-before-bound-values");
    let dir = tempfile::tempdir().unwrap();
    fs::copy(
        fixture.join("hushroom.sqlite3"),
        dir.path().join("hushroom.sqlite3"),
    )
    .unwrap();
    // Named so that git keeps it: `*.key` is ignored.
    fs::copy(
        fixture.join("master-key.bin"),
        dir.path().join("master.key"),
    )
    .unwrap();
    fs::create_dir(dir.path().join("media")).unwrap();
    fs::copy(
        fixture.join("media").join(MEDIA),
        dir.path().join("media").join(MEDIA),
    )
    .unwrap();
    dir
}

/// Each sealed value of the database, by column and row.
fn sealed_values(dir: &Path) -> BTreeMap<(String, i64), Vec<u8>> {
    let conn = Connection::open(dir.join("hushroom.sqlite3")).unwrap();
    let mut values = BTreeMap::new();
    for (table, column) in SEALED {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT rowid, {column} FROM {table} WHERE {column} IS NOT NULL"
            ))
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .unwrap();
        for row in rows {
            let (rowid, value) = row.unwrap();
            values.insert((format!("{table}.{column}"), rowid), value);
        }
    }
    values
}

fn user_version(dir: &Path) -> i64 {
    Connection::open(dir.join("hushroom.sqlite3"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

/// Everything the fixture was written with reads back as it was.
fn assert_holds_what_was_written(store: &CordnStore) {
    let keys = NostrKeys::from_secret_bytes([7u8; 32]).unwrap();
    assert_eq!(
        store.load_account().unwrap().unwrap().public_key_hex(),
        keys.public_key_hex()
    );
    for (gid, state) in [
        ("group-a", b"the state of group a"),
        ("group-b", b"the state of group b"),
    ] {
        assert_eq!(
            &**store.load_group(gid).unwrap().unwrap().state_bytes,
            state
        );
    }
    let messages = store.messages("group-a").unwrap();
    let read: Vec<_> = messages
        .iter()
        .map(|m| (m.event_id.as_str(), m.content.as_str(), m.media_key.clone()))
        .collect();
    assert_eq!(
        read,
        [
            ("event-a1", "hello from a", None),
            ("event-a2", "a picture", Some(vec![0x11; 32])),
        ]
    );
    assert_eq!(
        messages[1].tags,
        [vec!["e".to_string(), "tag of event-a2".to_string()]]
    );
    assert_eq!(
        store.messages("group-b").unwrap()[0].content,
        "hello from b"
    );

    let commits = store.pending_commits("group-b").unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].pre_state, b"before the commit");
    assert_eq!(commits[0].post_state, b"after the commit");
    assert_eq!(commits[0].followup, b"what is owed");
    assert_eq!(commits[0].status, commit_status::PENDING);

    for (kp_ref, private) in [("kp-1", 0x31u8), ("kp-2", 0x32u8)] {
        assert_eq!(
            store.load_key_package(kp_ref).unwrap().unwrap().priv_bytes,
            vec![private; 32]
        );
    }
    assert_eq!(
        store.blossom_servers().unwrap(),
        ["https://blossom.example.com"]
    );
    assert_eq!(store.call_servers().unwrap(), ["https://calls.example.com"]);
    assert_eq!(
        store
            .key_package_left_elsewhere(&"c0".repeat(32))
            .unwrap()
            .as_deref(),
        Some("kp-1")
    );
    assert_eq!(
        store.load_media_cache(MEDIA).unwrap().unwrap(),
        b"the bytes of a picture"
    );
}

#[test]
fn a_store_from_before_values_were_bound_opens_and_is_bound_on_its_first_start() {
    let dir = folder_from_before();
    let before = sealed_values(dir.path());
    assert_eq!(before.len(), 21, "every sealed value of the fixture");
    assert_eq!(user_version(dir.path()), 0);

    // The account is found, and its key is taken, before the store opens.
    assert!(hushroom_cordn::can_restore(dir.path()));
    assert!(locked_reason(dir.path()).is_none());

    let store = CordnStore::open(dir.path()).unwrap();
    assert_holds_what_was_written(&store);
    drop(store);

    let bound = sealed_values(dir.path());
    assert_eq!(user_version(dir.path()), 1);
    assert_eq!(bound.len(), before.len());
    for (place, value) in &bound {
        assert_ne!(value, &before[place], "{place:?} was sealed again");
        assert_eq!(value[0], 1, "{place:?} is in the bound form");
    }

    // A second start reads the same and seals nothing again.
    let store = CordnStore::open(dir.path()).unwrap();
    assert_holds_what_was_written(&store);
    drop(store);
    assert_eq!(sealed_values(dir.path()), bound);
    assert!(hushroom_cordn::can_restore(dir.path()));

    // Taken, the outbound echo is gone; read last for that reason.
    let store = CordnStore::open(dir.path()).unwrap();
    let echo = store
        .take_outbound_echo("c2VhbGVkIGVjaG8=")
        .unwrap()
        .unwrap();
    assert_eq!(echo.gid, "group-a");
    assert_eq!(echo.event_id, "event-echo");
    assert_eq!(echo.content, "on its way");
    assert_eq!(echo.tags, [vec!["p".to_string(), "cd".repeat(32)]]);
    assert_eq!(echo.media_key, Some(vec![0x22; 32]));
}

#[test]
fn two_starts_that_open_a_store_from_before_at_once_both_read_it() {
    for _ in 0..8 {
        let dir = folder_from_before();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let starts: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        let store = CordnStore::open(dir.path()).unwrap();
                        assert_holds_what_was_written(&store);
                    })
                })
                .collect();
            for start in starts {
                start.join().unwrap();
            }
        });
        assert_eq!(user_version(dir.path()), 1);
    }
}
