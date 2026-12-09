//! Encrypted SQLite local store, kept in the account's folder.

use crate::chat::folders::FolderDoc;
use crate::chat::kinds::KIND_SYSTEM;
use crate::chat::read_marks::{self, ReadMarkRow, ReadMarksDoc};
use crate::codec::backup::{
    BACKUP_MAGIC, BackupAccount, BackupCoordinator, BackupDocument, BackupExtension, BackupGroup,
    BackupGroupExtension, BackupManifest, BackupMessage, SCHEMA_VERSION,
};
use crate::instance;
use crate::mls::codecs::{CordnGroup, GroupMetadata, decode_state_envelope, encode_state_envelope};
use crate::nostr::NostrKeys;
use crate::nostr::nip46::Nip46SessionConfig;
use crate::nostr::profiles::ProfileDetails;
use crate::nostr::relay::normalize_relays;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("encryption error: {0}")]
    Crypto(String),
    #[error("{0}")]
    Invalid(String),
    /// The store's key stands in the way: the keychain did not give the key
    /// that seals it, or the key file is gone, damaged or not the saved
    /// account's. The text is whole sentences for the person, shown as it is.
    #[error("{0}")]
    Locked(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredMdConfig {
    pub enabled: bool,
    pub dek_hex: String,
    pub eph_hex: String,
    pub d_tag: String,
    pub relays: Vec<String>,
    pub servers: Vec<String>,
    pub connection_string: Option<String>,
    pub last_synced_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorRecord {
    pub pubkey: String,
    pub label: String,
    pub relays: Vec<String>,
    pub is_default: bool,
    pub created_at: i64,
    pub relays_pinned: bool,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredAccountAuth {
    Local { secret: [u8; 32] },
    Nip46(Nip46SessionConfig),
}

#[derive(Clone, Debug)]
pub struct GroupRecord {
    pub gid: String,
    pub coordinator_pubkey: String,
    pub epoch: u64,
    pub last_cursor: i64,
    pub fetch_cursor: i64,
    pub join_epoch: u64,
    pub status: String,
    pub metadata: Option<GroupMetadata>,
    /// The group's whole MLS state, secrets included: wiped when dropped.
    pub state_bytes: zeroize::Zeroizing<Vec<u8>>,
    pub created_at: i64,
    pub unread_count: u32,
    pub mention_count: u32,
    pub last_read_cursor: i64,
    pub member_count: usize,
    pub other_member: Option<String>,
    pub behind_cursor: Option<i64>,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRecord {
    pub gid: String,
    pub cursor: i64,
    pub event_id: String,
    pub sender: String,
    pub kind: i32,
    pub created_at: i64,
    pub at_ms: i64,
    pub direction: String,
    pub content: String,
    pub tags: Vec<Vec<String>>,
    pub media_key: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct KeyPackageRecord {
    pub kp_ref: String,
    pub coordinator_pubkey: String,
    pub kp_bytes: Vec<u8>,
    pub priv_bytes: Vec<u8>,
    pub is_last_resort: bool,
    pub consumed: bool,
    pub created_at: i64,
}

crate::mls::wipe::wipe_on_drop!(KeyPackageRecord { priv_bytes });

/// A key package this device holds, without its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPackageInfo {
    pub kp_ref: String,
    pub coordinator_pubkey: String,
    pub is_last_resort: bool,
    pub consumed: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WelcomeRecord {
    pub coordinator: String,
    pub kp_ref: String,
    pub at_ms: i64,
    pub after_cursor: Option<i64>,
    pub welcome_b64: String,
    pub status: String,
    /// The group the welcome is for. Known once the welcome has been read,
    /// which is before it is answered.
    pub gid: Option<String>,
    /// The member who made the welcome, read from it.
    pub sender_pk: Option<String>,
    /// The group's name, read from the welcome. `None` for a group without
    /// one and for a welcome that has not been read.
    pub group_name: Option<String>,
    /// How many members the group had when the welcome was made, the
    /// invited one included.
    pub member_count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequestRecord {
    pub coordinator: String,
    pub gid: String,
    pub requester_pk: String,
    pub at_ms: i64,
    pub kp_ref: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundEchoRecord {
    pub sealed_b64: String,
    pub gid: String,
    pub event_id: String,
    pub kind: i32,
    pub created_at: i64,
    pub content: String,
    pub tags: Vec<Vec<String>>,
    pub media_key: Option<Vec<u8>>,
}

/// A commit this account made, kept from before it is posted until the
/// group's stream has shown what became of it (Cordn multi-device section
/// 10.5: the commit's exact bytes, and the state before it to go back to).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCommitRecord {
    pub gid: String,
    /// The commit as posted. The stream gives the same text back.
    pub sealed_b64: String,
    /// The epoch the commit was made from.
    pub pre_epoch: u64,
    /// The group's state before the commit: where to go back to.
    pub pre_state: Vec<u8>,
    /// The group's state after it, which holds the only copy of the keys
    /// the commit made.
    pub post_state: Vec<u8>,
    /// See [`commit_status`].
    pub status: String,
    /// Where the commit sits in the stream, once it has been seen there.
    pub landed_cursor: Option<i64>,
    pub landed_at: Option<i64>,
    /// What is owed once the commit has landed, as the runtime wrote it.
    pub followup: Vec<u8>,
    pub created_at: i64,
}

crate::mls::wipe::wipe_on_drop!(PendingCommitRecord {
    pre_state,
    post_state
});

/// What is known of a commit's fate.
pub mod commit_status {
    /// Posted, or about to be; the stream has not shown it yet. The group
    /// runs on the state after the commit.
    pub const PENDING: &str = "pending";
    /// A whole read of the stream did not hold it, so the group went back
    /// to the state before. Kept in case the post arrives late.
    pub const WITHDRAWN: &str = "withdrawn";
    /// Seen in the stream on the state it was made from.
    pub const LANDED: &str = "landed";
    /// Another member's commit came first, and the group follows that one.
    pub const LOST: &str = "lost";
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AckRecord {
    pub coordinator: String,
    pub kind: String,
    pub gid: String,
    pub ref_id: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRecord {
    pub pubkey: String,
    pub details: ProfileDetails,
    pub updated_at: i64,
}

pub struct CordnStore {
    root: PathBuf,
    master_key: Zeroizing<[u8; 32]>,
    conn: Connection,
}

/// The saved account's sealed secret, when the database in `dir` holds one.
/// A folder without a database is left without one.
fn saved_account(dir: &Path) -> Option<SavedAccount> {
    let db_path = crate::device_key::database_path(dir);
    if !db_path.is_file() {
        return None;
    }
    let conn = Connection::open(&db_path).ok()?;
    conn.query_row("SELECT id, secret_enc FROM accounts LIMIT 1", [], |r| {
        Ok(SavedAccount {
            id: r.get(0)?,
            sealed: r.get(1)?,
        })
    })
    .ok()
}

/// The row of the saved account, its secret still sealed.
struct SavedAccount {
    id: String,
    sealed: Vec<u8>,
}

impl SavedAccount {
    /// The account's secret, read as these checks read it: in either form,
    /// since they come before the store has bound its values to their place.
    fn open(&self, master_key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        open_bound_or_earlier(master_key, ACCOUNT_SECRET.at(&[&self.id]), &self.sealed)
            .map(Zeroizing::new)
    }
}

/// The key of the one row of `accounts`.
const PRIMARY_ACCOUNT: &str = "primary";

const NOT_THE_ACCOUNTS_KEY: &str = "Hushroom could not open the account saved on this device: \
     the key file in its data folder, master.key, is not the one the account was saved with. \
     Put the right file back, or move the folder away to start again.";

/// Refuses a `master.key` that does not open the account saved in `dir`.
///
/// Signing in writes the account under whatever key the store holds, so a key
/// file put in the real one's place would otherwise be taken up without a
/// word: the saved account gone, and the next one sealed under a key whoever
/// placed the file knows.
fn key_opens_saved_account(dir: &Path, master_key: &[u8; 32]) -> Result<(), StoreError> {
    match saved_account(dir) {
        Some(saved) if saved.open(master_key).is_err() => {
            Err(StoreError::Locked(NOT_THE_ACCOUNTS_KEY.into()))
        }
        _ => Ok(()),
    }
}

/// Why the store in `dir` cannot be opened, when the reason is its key: the
/// keychain gave none or another, the key file is gone or damaged, or it is
/// not the key the saved account was sealed with. `None` when the key is not
/// what stands in the way.
pub fn locked_reason(dir: &Path) -> Option<String> {
    if let Some(reason) = crate::device_key::locked_reason(dir) {
        return Some(naming_folder(reason, dir));
    }
    let master_key = crate::device_key::read_master_key(dir).ok()?;
    key_opens_saved_account(dir, &master_key)
        .err()
        .map(|error| naming_folder(error.to_string(), dir))
}

/// Every such reason ends in what to do with the folder, so it says which.
fn naming_folder(reason: String, dir: &Path) -> String {
    format!("{reason} The folder is {}", dir.display())
}

/// Gives a database kept under its name of 0.0.7 and earlier the present
/// one, and says whether it did. Only for a folder nothing else has open:
/// the caller holds the lock on the data folder.
///
/// It is one rename, so a start cut short leaves the database whole under
/// one name or the other, and the store opens it under either. A database that was not closed has its last
/// writes in two files named after it; those are folded in first, and where
/// that cannot be done it is left under its earlier name for another start.
pub fn adopt_database_name(dir: &Path) -> Result<bool, StoreError> {
    use crate::device_key::{DATABASE, DATABASE_BEFORE};
    let before = dir.join(DATABASE_BEFORE);
    let now = dir.join(DATABASE);
    if now.exists() || !before.is_file() {
        return Ok(false);
    }
    let beside = |ending: &str| dir.join(format!("{DATABASE_BEFORE}{ending}"));
    let (wal, shm) = (beside("-wal"), beside("-shm"));
    if wal.exists() || shm.exists() {
        let conn = Connection::open(&before)?;
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        drop(conn);
        let pending = fs::metadata(&wal).map(|file| file.len()).unwrap_or(0);
        if busy != 0 || pending != 0 {
            return Ok(false);
        }
        // Empty by now, and nothing has the database open to want them.
        let _ = fs::remove_file(&wal);
        let _ = fs::remove_file(&shm);
    }
    fs::rename(&before, &now)?;
    Ok(true)
}

/// Returns `true` when `<dir>` contains an initialized, restorable account.
pub fn can_restore(dir: &Path) -> bool {
    if !dir.join("master.key").is_file() {
        return false;
    }
    let Ok(master_key) = crate::device_key::read_master_key(dir) else {
        return false;
    };
    let Some(saved) = saved_account(dir) else {
        return false;
    };
    let Ok(plain) = saved.open(&master_key) else {
        return false;
    };
    <[u8; 32]>::try_from(plain.as_slice()).is_ok()
        || serde_json::from_slice::<StoredAccountAuth>(&plain).is_ok()
}

impl CordnStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        fs::create_dir_all(root.join("media"))?;

        // Checked before the key file is rewritten or a table is changed.
        let master_key =
            crate::device_key::open_master_key(&root, |key| key_opens_saved_account(&root, key))
                .map_err(|error| match error {
                    StoreError::Locked(reason) => StoreError::Locked(naming_folder(reason, &root)),
                    other => other,
                })?;

        let conn = Connection::open(crate::device_key::database_path(&root))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS accounts (
                 id TEXT PRIMARY KEY,
                 pubkey TEXT NOT NULL,
                 secret_enc BLOB NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS coordinators (
                 pubkey TEXT PRIMARY KEY,
                 label TEXT NOT NULL,
                 relays_json TEXT NOT NULL,
                 is_default INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 relays_pinned INTEGER NOT NULL DEFAULT 0,
                 last_ok_at INTEGER,
                 last_error TEXT
             );
             CREATE TABLE IF NOT EXISTS groups (
                 gid TEXT PRIMARY KEY,
                 coordinator_pubkey TEXT NOT NULL,
                 epoch INTEGER NOT NULL,
                 last_cursor INTEGER NOT NULL,
                 fetch_cursor INTEGER NOT NULL,
                 join_epoch INTEGER NOT NULL,
                 status TEXT NOT NULL,
                 metadata_json TEXT,
                 state_enc BLOB NOT NULL,
                 created_at INTEGER NOT NULL,
                 unread_count INTEGER NOT NULL DEFAULT 0,
                 mention_count INTEGER NOT NULL DEFAULT 0,
                 last_read_cursor INTEGER NOT NULL DEFAULT 0,
                 member_count INTEGER NOT NULL DEFAULT 1,
                 other_member TEXT,
                 behind_cursor INTEGER,
                 branch TEXT
             );
             CREATE TABLE IF NOT EXISTS messages (
                 gid TEXT NOT NULL,
                 cursor INTEGER NOT NULL,
                 event_id TEXT NOT NULL,
                 sender TEXT NOT NULL,
                 kind INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 at_ms INTEGER NOT NULL,
                 direction TEXT NOT NULL,
                 content_enc BLOB NOT NULL,
                 tags_enc BLOB NOT NULL,
                 media_key_enc BLOB,
                 PRIMARY KEY (gid, event_id)
             );
             CREATE INDEX IF NOT EXISTS idx_messages_gid_cursor ON messages(gid, cursor);
             CREATE TABLE IF NOT EXISTS outbound_echoes (
                 sealed_b64 TEXT PRIMARY KEY,
                 gid TEXT NOT NULL,
                 event_id TEXT NOT NULL,
                 kind INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 content_enc BLOB NOT NULL,
                 tags_enc BLOB NOT NULL,
                 media_key_enc BLOB
             );
             CREATE TABLE IF NOT EXISTS pending_commits (
                 gid TEXT NOT NULL,
                 sealed_b64 TEXT NOT NULL,
                 pre_epoch INTEGER NOT NULL,
                 pre_state_enc BLOB NOT NULL,
                 post_state_enc BLOB NOT NULL,
                 status TEXT NOT NULL,
                 landed_cursor INTEGER,
                 landed_at INTEGER,
                 followup_enc BLOB NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY (gid, sealed_b64)
             );
             CREATE TABLE IF NOT EXISTS key_packages (
                 kp_ref TEXT PRIMARY KEY,
                 coordinator_pubkey TEXT NOT NULL,
                 kp_bytes BLOB NOT NULL,
                 priv_enc BLOB NOT NULL,
                 is_last_resort INTEGER NOT NULL,
                 consumed INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS welcomes (
                 coordinator_pubkey TEXT NOT NULL,
                 kp_ref TEXT NOT NULL,
                 at_ms INTEGER NOT NULL,
                 after_cursor INTEGER,
                 welcome_b64 TEXT NOT NULL,
                 status TEXT NOT NULL,
                 gid TEXT,
                 sender_pk TEXT,
                 group_name TEXT,
                 member_count INTEGER,
                 PRIMARY KEY (coordinator_pubkey, kp_ref, at_ms)
             );
             CREATE TABLE IF NOT EXISTS join_requests (
                 coordinator_pubkey TEXT NOT NULL,
                 gid TEXT NOT NULL,
                 requester_pk TEXT NOT NULL,
                 at_ms INTEGER NOT NULL,
                 kp_ref TEXT,
                 status TEXT NOT NULL,
                 PRIMARY KEY (coordinator_pubkey, gid, requester_pk, at_ms)
             );
             CREATE TABLE IF NOT EXISTS acks (
                 coordinator_pubkey TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 gid TEXT NOT NULL,
                 ref_id TEXT NOT NULL,
                 at_ms INTEGER NOT NULL,
                 PRIMARY KEY (coordinator_pubkey, kind, gid, ref_id, at_ms)
             );
             CREATE TABLE IF NOT EXISTS profiles (
                 pubkey TEXT PRIMARY KEY,
                 name TEXT,
                 display_name TEXT,
                 picture TEXT,
                 about TEXT,
                 nip05 TEXT,
                 lud16 TEXT,
                 updated_at INTEGER NOT NULL,
                 banner TEXT
             );
             CREATE TABLE IF NOT EXISTS kv (
                 key TEXT PRIMARY KEY,
                 val_enc BLOB NOT NULL
             );",
        )?;

        // Migrate existing Phase 1 databases seamlessly.
        for ddl in [
            "ALTER TABLE coordinators ADD COLUMN relays_pinned INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE coordinators ADD COLUMN last_ok_at INTEGER",
            "ALTER TABLE coordinators ADD COLUMN last_error TEXT",
            "ALTER TABLE groups ADD COLUMN last_read_cursor INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE welcomes ADD COLUMN member_count INTEGER",
            "ALTER TABLE profiles ADD COLUMN banner TEXT",
            "UPDATE groups SET last_read_cursor = last_cursor WHERE last_read_cursor = 0 AND unread_count = 0 AND last_cursor > 0",
        ] {
            let _ = conn.execute(ddl, []);
        }

        let store = Self {
            root,
            master_key,
            conn,
        };
        store.bind_sealed_values()?;
        Ok(store)
    }

    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    fn seal(&self, place: Place<'_>, plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        seal_with_key(&self.master_key, place, plain)
    }

    fn open_blob(&self, place: Place<'_>, sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
        open_with_key(&self.master_key, place, sealed)
    }

    /// Seals again, bound to its place, each value that a database written
    /// before values were bound holds in the earlier form, all in one
    /// transaction; from then on a value in that form is refused. Done
    /// once: the database's `user_version` says it was.
    ///
    /// A value that opens neither way is left as it was, and reading it
    /// fails as it did before.
    fn bind_sealed_values(&self) -> Result<(), StoreError> {
        let bound = |conn: &Connection| -> Result<bool, StoreError> {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            Ok(version >= VALUES_BOUND)
        };
        if bound(&self.conn)? {
            return Ok(());
        }
        // Taken for writing from the start, and asked again once it is: two
        // windows can open the folder at once, and the second then waits
        // for the first and finds the work done, where in a transaction
        // that read first it would be refused its write.
        let writes = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if bound(&self.conn)? {
            return Ok(());
        }
        let cipher = cipher_for(&self.master_key)?;
        for column in SEALED_COLUMNS {
            self.bind_column(&cipher, column)?;
        }
        self.conn
            .execute_batch(&format!("PRAGMA user_version = {VALUES_BOUND}"))?;
        writes.commit()?;
        Ok(())
    }

    /// Binds the values of one column, a batch of rows at a time.
    fn bind_column(
        &self,
        cipher: &Aes256Gcm,
        column: &'static SealedColumn,
    ) -> Result<(), StoreError> {
        const BATCH: i64 = 256;
        let SealedColumn {
            table,
            column: name,
            key,
        } = *column;
        let mut select = self.conn.prepare(&format!(
            "SELECT rowid, {name}, {} FROM {table}
             WHERE rowid > ?1 AND {name} IS NOT NULL ORDER BY rowid LIMIT ?2",
            key.join(", ")
        ))?;
        let mut update = self
            .conn
            .prepare(&format!("UPDATE {table} SET {name} = ?1 WHERE rowid = ?2"))?;
        let mut after = i64::MIN;
        loop {
            let rows = select
                .query_map(params![after, BATCH], |r| {
                    let row: Option<Vec<String>> = (0..key.len())
                        .map(|i| r.get_ref(2 + i).map(|v| v.as_str().ok().map(str::to_owned)))
                        .collect::<Result<_, _>>()?;
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, row))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let Some(&(last, ..)) = rows.last() else {
                return Ok(());
            };
            after = last;
            for (rowid, sealed, row) in rows {
                // A row whose key is not text was not written by the store.
                let Some(row) = row else { continue };
                let row: Vec<&str> = row.iter().map(String::as_str).collect();
                let place = column.at(&row);
                if open_bound(cipher, place, &sealed)
                    .map(Zeroizing::new)
                    .is_some()
                {
                    continue;
                }
                let Some(plain) = open_unbound(cipher, &sealed).map(Zeroizing::new) else {
                    continue;
                };
                update.execute(params![self.seal(place, &plain)?, rowid])?;
            }
        }
    }

    /// Standalone handle for encrypted media-cache files on disk, usable off
    /// the main store lock and on blocking threads.
    pub fn media_cache(&self) -> MediaCache {
        MediaCache {
            root: self.root.clone(),
            master_key: self.master_key.clone(),
        }
    }

    // ---- Accounts

    pub fn set_account(&self, keys: &NostrKeys, created_at: i64) -> Result<(), StoreError> {
        let mut sec = *keys.secret_bytes();
        let enc = self.seal(ACCOUNT_SECRET.at(&[PRIMARY_ACCOUNT]), &sec)?;
        sec.zeroize();
        let pk = keys.public_key_hex();
        self.conn.execute("DELETE FROM accounts", [])?;
        self.conn.execute(
            "INSERT INTO accounts (id, pubkey, secret_enc, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![PRIMARY_ACCOUNT, pk, enc, created_at],
        )?;
        Ok(())
    }

    pub fn set_nip46_account(
        &self,
        cfg: &Nip46SessionConfig,
        created_at: i64,
    ) -> Result<(), StoreError> {
        let mut payload = serde_json::to_vec(&StoredAccountAuth::Nip46(cfg.clone()))
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        let enc = self.seal(ACCOUNT_SECRET.at(&[PRIMARY_ACCOUNT]), &payload)?;
        payload.zeroize();
        self.conn.execute("DELETE FROM accounts", [])?;
        self.conn.execute(
            "INSERT INTO accounts (id, pubkey, secret_enc, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![
                PRIMARY_ACCOUNT,
                cfg.user_pubkey.to_ascii_lowercase(),
                enc,
                created_at
            ],
        )?;
        Ok(())
    }

    pub fn load_account_auth(&self) -> Result<Option<StoredAccountAuth>, StoreError> {
        let row: Option<(String, Vec<u8>)> = self
            .conn
            .query_row("SELECT id, secret_enc FROM accounts LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        match row {
            Some((id, enc)) => {
                let mut plain = self.open_blob(ACCOUNT_SECRET.at(&[&id]), &enc)?;
                if let Ok(sec) = <[u8; 32]>::try_from(plain.as_slice()) {
                    plain.zeroize();
                    return Ok(Some(StoredAccountAuth::Local { secret: sec }));
                }
                let auth = serde_json::from_slice::<StoredAccountAuth>(&plain)
                    .map_err(|e| StoreError::Crypto(format!("invalid auth record: {e}")))?;
                plain.zeroize();
                Ok(Some(auth))
            }
            None => Ok(None),
        }
    }

    pub fn load_account(&self) -> Result<Option<NostrKeys>, StoreError> {
        match self.load_account_auth()? {
            Some(StoredAccountAuth::Local { mut secret }) => {
                let res = NostrKeys::from_secret_bytes(secret)
                    .map(Some)
                    .map_err(|e| StoreError::Crypto(e.to_string()));
                secret.zeroize();
                res
            }
            Some(StoredAccountAuth::Nip46(_)) | None => Ok(None),
        }
    }

    // ---- Coordinators & Blossom servers

    pub fn ensure_default_coordinators(
        &self,
        now_ms: i64,
    ) -> Result<Vec<CoordinatorRecord>, StoreError> {
        let existing = self.coordinators()?;
        if !existing.is_empty() {
            return Ok(existing);
        }
        let default_pubkey = instance::active().default_coordinator().pubkey;
        for c in instance::active().coordinators {
            self.upsert_coordinator(&CoordinatorRecord {
                pubkey: c.pubkey.to_string(),
                label: c.label.to_string(),
                relays: c.relays.iter().map(|s| s.to_string()).collect(),
                is_default: c.pubkey == default_pubkey,
                created_at: now_ms,
                relays_pinned: false,
                last_ok_at: None,
                last_error: None,
            })?;
        }
        self.coordinators()
    }

    pub fn upsert_coordinator(&self, c: &CoordinatorRecord) -> Result<(), StoreError> {
        let relays_json = serde_json::to_string(&c.relays).unwrap_or_else(|_| "[]".into());
        if c.is_default {
            self.conn
                .execute("UPDATE coordinators SET is_default = 0", [])?;
        }
        self.conn.execute(
            "INSERT INTO coordinators (pubkey, label, relays_json, is_default, created_at, relays_pinned, last_ok_at, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(pubkey) DO UPDATE SET
               label = excluded.label,
               relays_json = excluded.relays_json,
               is_default = excluded.is_default,
               relays_pinned = excluded.relays_pinned",
            params![
                c.pubkey.to_ascii_lowercase(),
                c.label,
                relays_json,
                if c.is_default { 1 } else { 0 },
                c.created_at,
                if c.relays_pinned { 1 } else { 0 },
                c.last_ok_at,
                c.last_error,
            ],
        )?;
        Ok(())
    }

    pub fn set_default_coordinator(&self, pubkey: &str) -> Result<(), StoreError> {
        let pk = pubkey.to_ascii_lowercase();
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM coordinators WHERE pubkey = ?1",
            params![pk],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(StoreError::Invalid("Coordinator not found".into()));
        }
        self.conn
            .execute("UPDATE coordinators SET is_default = 0", [])?;
        self.conn.execute(
            "UPDATE coordinators SET is_default = 1 WHERE pubkey = ?1",
            params![pk],
        )?;
        Ok(())
    }

    pub fn update_coordinator_relays(
        &self,
        pubkey: &str,
        relays: &[String],
        pinned: bool,
    ) -> Result<(), StoreError> {
        let norm = normalize_relays(relays);
        let relays_json = serde_json::to_string(&norm).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "UPDATE coordinators SET relays_json = ?1, relays_pinned = ?2 WHERE pubkey = ?3",
            params![
                relays_json,
                if pinned { 1 } else { 0 },
                pubkey.to_ascii_lowercase()
            ],
        )?;
        Ok(())
    }

    pub fn set_coordinator_health(
        &self,
        pubkey: &str,
        ok_at: Option<i64>,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        let pk = pubkey.to_ascii_lowercase();
        if let Some(ts) = ok_at {
            self.conn.execute(
                "UPDATE coordinators SET last_ok_at = ?1, last_error = NULL WHERE pubkey = ?2",
                params![ts, pk],
            )?;
        } else {
            self.conn.execute(
                "UPDATE coordinators SET last_error = ?1 WHERE pubkey = ?2",
                params![error, pk],
            )?;
        }
        Ok(())
    }

    pub fn remove_coordinator(&self, pubkey: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM coordinators WHERE pubkey = ?1",
            params![pubkey.to_ascii_lowercase()],
        )?;
        Ok(())
    }

    pub fn coordinators(&self) -> Result<Vec<CoordinatorRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT pubkey, label, relays_json, is_default, created_at, relays_pinned, last_ok_at, last_error
             FROM coordinators ORDER BY is_default DESC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let relays_str: String = r.get(2)?;
            let relays: Vec<String> = serde_json::from_str(&relays_str).unwrap_or_default();
            Ok(CoordinatorRecord {
                pubkey: r.get(0)?,
                label: r.get(1)?,
                relays,
                is_default: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
                relays_pinned: r.get::<_, i64>(5)? != 0,
                last_ok_at: r.get(6)?,
                last_error: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    fn kv_url_list(&self, key: &str, fallback: &[&str]) -> Result<Vec<String>, StoreError> {
        if let Some(raw) = self.get_kv(key)?
            && let Ok(list) = serde_json::from_slice::<Vec<String>>(&raw)
            && !list.is_empty()
        {
            return Ok(list);
        }
        Ok(fallback.iter().map(|s| s.to_string()).collect())
    }

    pub fn discovery_relays(&self) -> Result<Vec<String>, StoreError> {
        self.kv_url_list("discovery_relays", instance::active().profile_relays)
    }

    pub fn set_discovery_relays(&self, relays: &[String]) -> Result<(), StoreError> {
        let norm = normalize_relays(relays);
        let json = serde_json::to_vec(&norm).unwrap_or_else(|_| b"[]".to_vec());
        self.set_kv("discovery_relays", &json)
    }

    pub fn search_relays(&self) -> Result<Vec<String>, StoreError> {
        self.kv_url_list("search_relays", instance::active().search_relays)
    }

    pub fn set_search_relays(&self, relays: &[String]) -> Result<(), StoreError> {
        let norm = normalize_relays(relays);
        let json = serde_json::to_vec(&norm).unwrap_or_else(|_| b"[]".to_vec());
        self.set_kv("search_relays", &json)
    }

    pub fn blossom_servers(&self) -> Result<Vec<String>, StoreError> {
        self.kv_url_list("blossom_servers", instance::active().blossom_servers)
    }

    pub fn set_blossom_servers(&self, servers: &[String]) -> Result<(), StoreError> {
        let norm = normalize_http_urls(servers);
        let json = serde_json::to_vec(&norm).unwrap_or_else(|_| b"[]".to_vec());
        self.set_kv("blossom_servers", &json)
    }

    /// Hushwire token-service instances the user can start calls on; seeded
    /// with the known public instances when unset.
    pub fn call_servers(&self) -> Result<Vec<String>, StoreError> {
        self.kv_url_list("call_servers", instance::active().call_servers)
    }

    pub fn set_call_servers(&self, servers: &[String]) -> Result<(), StoreError> {
        let norm = normalize_http_urls(servers);
        let json = serde_json::to_vec(&norm).unwrap_or_else(|_| b"[]".to_vec());
        self.set_kv("call_servers", &json)
    }

    /// The Hushwire instance new calls start on. Falls back to the first
    /// configured server, then the hardcoded default, so a removed active
    /// server never leaves calls unroutable.
    pub fn call_service_active(&self) -> Result<String, StoreError> {
        if let Some(raw) = self.get_kv("call_service_active")?
            && let Ok(text) = String::from_utf8(raw)
        {
            let trimmed = text.trim().trim_end_matches('/').to_owned();
            if !trimmed.is_empty() {
                return Ok(trimmed);
            }
        }
        Ok(self
            .call_servers()?
            .into_iter()
            .next()
            .unwrap_or_else(|| instance::active().call_service.to_owned()))
    }

    pub fn set_call_service_active(&self, service: &str) -> Result<(), StoreError> {
        self.set_kv("call_service_active", service.trim().as_bytes())
    }

    // ---- Groups

    pub fn save_group(&self, g: &GroupRecord) -> Result<(), StoreError> {
        let state_enc = self.seal(GROUP_STATE.at(&[&g.gid]), &g.state_bytes)?;
        let meta_json = g.metadata.as_ref().map(|m| {
            json!({
                "name": m.name,
                "description": m.description,
                "admins": m.admin_pubkeys,
                "icon": m.icon,
                "imageUrl": m.image_url,
            })
            .to_string()
        });
        self.conn.execute(
            "INSERT INTO groups (
                gid, coordinator_pubkey, epoch, last_cursor, fetch_cursor, join_epoch,
                status, metadata_json, state_enc, created_at, unread_count, mention_count,
                last_read_cursor, member_count, other_member, behind_cursor, branch
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(gid) DO UPDATE SET
                coordinator_pubkey = excluded.coordinator_pubkey,
                epoch = excluded.epoch,
                last_cursor = excluded.last_cursor,
                fetch_cursor = excluded.fetch_cursor,
                status = excluded.status,
                metadata_json = excluded.metadata_json,
                state_enc = excluded.state_enc,
                unread_count = excluded.unread_count,
                mention_count = excluded.mention_count,
                last_read_cursor = MAX(groups.last_read_cursor, excluded.last_read_cursor),
                member_count = excluded.member_count,
                other_member = excluded.other_member,
                behind_cursor = excluded.behind_cursor,
                branch = excluded.branch",
            params![
                g.gid,
                g.coordinator_pubkey.to_ascii_lowercase(),
                g.epoch as i64,
                g.last_cursor,
                g.fetch_cursor,
                g.join_epoch as i64,
                g.status,
                meta_json,
                state_enc,
                g.created_at,
                g.unread_count as i64,
                g.mention_count as i64,
                g.last_read_cursor,
                g.member_count as i64,
                g.other_member,
                g.behind_cursor,
                g.branch
            ],
        )?;
        Ok(())
    }

    pub fn load_group(&self, gid: &str) -> Result<Option<GroupRecord>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT gid, coordinator_pubkey, epoch, last_cursor, fetch_cursor, join_epoch,
                        status, metadata_json, state_enc, created_at, unread_count, mention_count,
                        last_read_cursor, member_count, other_member, behind_cursor, branch
                 FROM groups WHERE gid = ?1",
                params![gid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Vec<u8>>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, i64>(10)?,
                        r.get::<_, i64>(11)?,
                        r.get::<_, i64>(12)?,
                        r.get::<_, i64>(13)?,
                        r.get::<_, Option<String>>(14)?,
                        r.get::<_, Option<i64>>(15)?,
                        r.get::<_, Option<String>>(16)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((
                gid,
                coordinator_pubkey,
                epoch,
                last_cursor,
                fetch_cursor,
                join_epoch,
                status,
                meta_json,
                state_enc,
                created_at,
                unread_count,
                mention_count,
                last_read_cursor,
                member_count,
                other_member,
                behind_cursor,
                branch,
            )) => {
                let state_bytes = self.open_blob(GROUP_STATE.at(&[&gid]), &state_enc)?.into();
                Ok(Some(GroupRecord {
                    gid,
                    coordinator_pubkey,
                    epoch: epoch.max(0) as u64,
                    last_cursor,
                    fetch_cursor,
                    join_epoch: join_epoch.max(0) as u64,
                    status,
                    metadata: meta_json.as_deref().and_then(parse_metadata_json),
                    state_bytes,
                    created_at,
                    unread_count: unread_count.max(0) as u32,
                    mention_count: mention_count.max(0) as u32,
                    last_read_cursor,
                    member_count: member_count.max(0) as usize,
                    other_member,
                    behind_cursor,
                    branch,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn groups(&self) -> Result<Vec<GroupRecord>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT gid FROM groups ORDER BY created_at DESC")?;
        let gids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(gids.len());
        for gid in gids {
            if let Some(g) = self.load_group(&gid)? {
                out.push(g);
            }
        }
        Ok(out)
    }

    pub fn mark_group_read(&self, gid: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE groups
             SET unread_count = 0,
                 mention_count = 0,
                 last_read_cursor = MAX(last_read_cursor, last_cursor)
             WHERE gid = ?1",
            params![gid],
        )?;
        Ok(())
    }

    /// Reads local `last_read_cursor` state across all known groups (including removed chats
    /// so read markers carry across sessions and devices, matching Staircase `ReadMarkerSync`).
    pub fn read_mark_rows(&self) -> Result<Vec<ReadMarkRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT g.gid,
                    g.last_read_cursor,
                    COALESCE(
                        (SELECT MAX(m.at_ms) FROM messages m WHERE m.gid = g.gid),
                        CASE WHEN g.created_at < 100000000000 THEN g.created_at * 1000 ELSE g.created_at END
                    ) AS updated_at
             FROM groups g",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ReadMarkRow {
                gid: r.get(0)?,
                last_read_cursor: r.get(1)?,
                updated_at: r.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Advances `last_read_cursor` (and clears or trims `unread_count`) for any local group
    /// whose 16-hex key in `doc` has a higher remote cursor. Returns updated group IDs.
    pub fn raise_read_marks(&self, doc: &ReadMarksDoc) -> Result<Vec<String>, StoreError> {
        if doc.marks.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT gid, last_cursor, last_read_cursor, unread_count FROM groups")?;
        let existing: Vec<(String, i64, i64, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut changed = Vec::new();
        for (gid, last_cursor, cur_read, cur_unread) in existing {
            let Some(mark) = doc.marks.get(&read_marks::key(&gid)) else {
                continue;
            };
            if mark.cursor <= cur_read {
                continue;
            }
            if mark.cursor >= last_cursor || cur_unread <= 0 {
                self.conn.execute(
                    "UPDATE groups
                     SET last_read_cursor = MAX(last_read_cursor, ?1),
                         unread_count = 0,
                         mention_count = 0
                     WHERE gid = ?2",
                    params![mark.cursor, gid],
                )?;
            } else {
                let remaining_unread: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM messages WHERE gid = ?1 AND cursor > ?2 AND direction = 'in'",
                    params![gid, mark.cursor],
                    |r| r.get(0),
                )?;
                let capped = remaining_unread.min(cur_unread).max(0);
                self.conn.execute(
                    "UPDATE groups
                     SET last_read_cursor = MAX(last_read_cursor, ?1),
                         unread_count = ?2,
                         mention_count = CASE WHEN ?2 = 0 THEN 0 ELSE mention_count END
                     WHERE gid = ?3",
                    params![mark.cursor, capped, gid],
                )?;
            }
            changed.push(gid);
        }
        Ok(changed)
    }

    pub fn set_group_status(&self, gid: &str, status: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE groups SET status = ?1 WHERE gid = ?2",
            params![status, gid],
        )?;
        Ok(())
    }

    // ---- Messages & Outbound Echoes

    pub fn insert_messages(&self, msgs: &[MessageRecord]) -> Result<usize, StoreError> {
        let mut inserted = 0;
        for m in msgs {
            let row = [m.gid.as_str(), m.event_id.as_str()];
            let content_enc = self.seal(MESSAGE_CONTENT.at(&row), m.content.as_bytes())?;
            let tags_json = serde_json::to_vec(&m.tags).unwrap_or_else(|_| b"[]".to_vec());
            let tags_enc = self.seal(MESSAGE_TAGS.at(&row), &tags_json)?;
            let media_key_enc = match &m.media_key {
                Some(mk) => Some(self.seal(MESSAGE_MEDIA_KEY.at(&row), mk)?),
                None => None,
            };
            let n = self.conn.execute(
                "INSERT OR IGNORE INTO messages
                 (gid, cursor, event_id, sender, kind, created_at, at_ms, direction, content_enc, tags_enc, media_key_enc)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    m.gid,
                    m.cursor,
                    m.event_id,
                    m.sender.to_ascii_lowercase(),
                    m.kind,
                    m.created_at,
                    m.at_ms,
                    m.direction,
                    content_enc,
                    tags_enc,
                    media_key_enc,
                ],
            )?;
            inserted += n;
        }
        Ok(inserted)
    }

    /// Deletes the rows of a group whose event id starts with `prefix`, and
    /// says how many there were. For rows this device wrote itself, such as
    /// the lines saying a message could not be read.
    pub fn delete_messages_with_event_prefix(
        &self,
        gid: &str,
        prefix: &str,
    ) -> Result<usize, StoreError> {
        let deleted = self.conn.execute(
            "DELETE FROM messages WHERE gid = ?1 AND substr(event_id, 1, ?3) = ?2",
            params![gid, prefix, prefix.len() as i64],
        )?;
        Ok(deleted)
    }

    pub fn has_message_event(&self, gid: &str, event_id: &str) -> Result<bool, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE gid = ?1 AND event_id = ?2",
            params![gid, event_id],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn has_message_cursor(&self, gid: &str, cursor: i64) -> Result<bool, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE gid = ?1 AND cursor = ?2 AND cursor > 0",
            params![gid, cursor],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn messages(&self, gid: &str) -> Result<Vec<MessageRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT gid, cursor, event_id, sender, kind, created_at, at_ms, direction,
                    content_enc, tags_enc, media_key_enc
             FROM messages WHERE gid = ?1
             ORDER BY cursor ASC, created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![gid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i32>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Vec<u8>>(8)?,
                r.get::<_, Vec<u8>>(9)?,
                r.get::<_, Option<Vec<u8>>>(10)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                gid,
                cursor,
                event_id,
                sender,
                kind,
                created_at,
                at_ms,
                direction,
                content_enc,
                tags_enc,
                media_key_enc,
            ) = row?;
            let row = [gid.as_str(), event_id.as_str()];
            let content =
                String::from_utf8(self.open_blob(MESSAGE_CONTENT.at(&row), &content_enc)?)
                    .map_err(|e| StoreError::Crypto(e.to_string()))?;
            let tags_bytes = self.open_blob(MESSAGE_TAGS.at(&row), &tags_enc)?;
            let tags: Vec<Vec<String>> = serde_json::from_slice(&tags_bytes).unwrap_or_default();
            let media_key = match media_key_enc {
                Some(enc) => Some(self.open_blob(MESSAGE_MEDIA_KEY.at(&row), &enc)?),
                None => None,
            };
            out.push(MessageRecord {
                gid,
                cursor,
                event_id,
                sender,
                kind,
                created_at,
                at_ms,
                direction,
                content,
                tags,
                media_key,
            });
        }
        Ok(out)
    }

    pub fn record_outbound_echo(&self, echo: &OutboundEchoRecord) -> Result<(), StoreError> {
        let row = [echo.sealed_b64.as_str()];
        let content_enc = self.seal(ECHO_CONTENT.at(&row), echo.content.as_bytes())?;
        let tags_json = serde_json::to_vec(&echo.tags).unwrap_or_else(|_| b"[]".to_vec());
        let tags_enc = self.seal(ECHO_TAGS.at(&row), &tags_json)?;
        let media_key_enc = match &echo.media_key {
            Some(mk) => Some(self.seal(ECHO_MEDIA_KEY.at(&row), mk)?),
            None => None,
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO outbound_echoes
             (sealed_b64, gid, event_id, kind, created_at, content_enc, tags_enc, media_key_enc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                echo.sealed_b64,
                echo.gid,
                echo.event_id,
                echo.kind,
                echo.created_at,
                content_enc,
                tags_enc,
                media_key_enc,
            ],
        )?;
        Ok(())
    }

    /// Writes a commit's record, replacing the one for the same commit.
    pub fn save_pending_commit(&self, commit: &PendingCommitRecord) -> Result<(), StoreError> {
        let row = [commit.gid.as_str(), commit.sealed_b64.as_str()];
        self.conn.execute(
            "INSERT OR REPLACE INTO pending_commits
             (gid, sealed_b64, pre_epoch, pre_state_enc, post_state_enc, status,
              landed_cursor, landed_at, followup_enc, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                commit.gid,
                commit.sealed_b64,
                commit.pre_epoch as i64,
                self.seal(COMMIT_PRE_STATE.at(&row), &commit.pre_state)?,
                self.seal(COMMIT_POST_STATE.at(&row), &commit.post_state)?,
                commit.status,
                commit.landed_cursor,
                commit.landed_at,
                self.seal(COMMIT_FOLLOWUP.at(&row), &commit.followup)?,
                commit.created_at,
            ],
        )?;
        Ok(())
    }

    /// The commits of this account whose fate in `gid` is not yet closed,
    /// oldest first. Nearly always none.
    pub fn pending_commits(&self, gid: &str) -> Result<Vec<PendingCommitRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT gid, sealed_b64, pre_epoch, pre_state_enc, post_state_enc, status,
                    landed_cursor, landed_at, followup_enc, created_at
             FROM pending_commits WHERE gid = ?1 ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map(params![gid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<i64>>(7)?,
                r.get::<_, Vec<u8>>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })?;
        let mut commits = Vec::new();
        for row in rows {
            let (
                gid,
                sealed_b64,
                pre_epoch,
                pre,
                post,
                status,
                landed_cursor,
                landed_at,
                followup,
                created_at,
            ) = row?;
            let row = [gid.as_str(), sealed_b64.as_str()];
            let pre_state = self.open_blob(COMMIT_PRE_STATE.at(&row), &pre)?;
            let post_state = self.open_blob(COMMIT_POST_STATE.at(&row), &post)?;
            let followup = self.open_blob(COMMIT_FOLLOWUP.at(&row), &followup)?;
            commits.push(PendingCommitRecord {
                gid,
                sealed_b64,
                pre_epoch: pre_epoch as u64,
                pre_state,
                post_state,
                status,
                landed_cursor,
                landed_at,
                followup,
                created_at,
            });
        }
        Ok(commits)
    }

    /// The groups that have a commit record of any status.
    pub fn groups_with_pending_commits(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT gid FROM pending_commits")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_pending_commit(&self, gid: &str, sealed_b64: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM pending_commits WHERE gid = ?1 AND sealed_b64 = ?2",
            params![gid, sealed_b64],
        )?;
        Ok(())
    }

    pub fn take_outbound_echo(
        &self,
        sealed_b64: &str,
    ) -> Result<Option<OutboundEchoRecord>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT sealed_b64, gid, event_id, kind, created_at, content_enc, tags_enc, media_key_enc
                 FROM outbound_echoes WHERE sealed_b64 = ?1",
                params![sealed_b64],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i32>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, Vec<u8>>(5)?,
                        r.get::<_, Vec<u8>>(6)?,
                        r.get::<_, Option<Vec<u8>>>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((sealed_b64, gid, event_id, kind, created_at, c_enc, t_enc, mk_enc)) = row else {
            return Ok(None);
        };
        self.conn.execute(
            "DELETE FROM outbound_echoes WHERE sealed_b64 = ?1",
            params![sealed_b64],
        )?;
        let row = [sealed_b64.as_str()];
        let content = String::from_utf8(self.open_blob(ECHO_CONTENT.at(&row), &c_enc)?)
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        let tags: Vec<Vec<String>> =
            serde_json::from_slice(&self.open_blob(ECHO_TAGS.at(&row), &t_enc)?)
                .unwrap_or_default();
        let media_key = match mk_enc {
            Some(enc) => Some(self.open_blob(ECHO_MEDIA_KEY.at(&row), &enc)?),
            None => None,
        };
        Ok(Some(OutboundEchoRecord {
            sealed_b64,
            gid,
            event_id,
            kind,
            created_at,
            content,
            tags,
            media_key,
        }))
    }

    // ---- Key packages, welcomes, join requests, acks

    pub fn save_key_package(&self, kp: &KeyPackageRecord) -> Result<(), StoreError> {
        let priv_enc = self.seal(KEY_PACKAGE_PRIVATE.at(&[&kp.kp_ref]), &kp.priv_bytes)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO key_packages
             (kp_ref, coordinator_pubkey, kp_bytes, priv_enc, is_last_resort, consumed, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                kp.kp_ref,
                kp.coordinator_pubkey.to_ascii_lowercase(),
                kp.kp_bytes,
                priv_enc,
                if kp.is_last_resort { 1 } else { 0 },
                if kp.consumed { 1 } else { 0 },
                kp.created_at
            ],
        )?;
        Ok(())
    }

    pub fn load_key_package(&self, kp_ref: &str) -> Result<Option<KeyPackageRecord>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT kp_ref, coordinator_pubkey, kp_bytes, priv_enc, is_last_resort, consumed, created_at
                 FROM key_packages WHERE kp_ref = ?1",
                params![kp_ref],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                        r.get::<_, i64>(4)? != 0,
                        r.get::<_, i64>(5)? != 0,
                        r.get::<_, i64>(6)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((kp_ref, coord, kp_bytes, priv_enc, is_last_resort, consumed, created_at)) => {
                let priv_bytes = self.open_blob(KEY_PACKAGE_PRIVATE.at(&[&kp_ref]), &priv_enc)?;
                Ok(Some(KeyPackageRecord {
                    kp_ref,
                    coordinator_pubkey: coord,
                    kp_bytes,
                    priv_bytes,
                    is_last_resort,
                    consumed,
                    created_at,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn last_resort_key_package(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<Option<KeyPackageRecord>, StoreError> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT kp_ref FROM key_packages
                 WHERE coordinator_pubkey = ?1 AND is_last_resort = 1 AND consumed = 0
                 ORDER BY created_at DESC LIMIT 1",
                params![coordinator_pubkey.to_ascii_lowercase()],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            Some(kp_ref) => self.load_key_package(&kp_ref),
            None => Ok(None),
        }
    }

    /// Every key package this device holds, newest first, without the
    /// private half: what a list of them needs.
    pub fn key_package_infos(&self) -> Result<Vec<KeyPackageInfo>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT kp_ref, coordinator_pubkey, is_last_resort, consumed, created_at
             FROM key_packages ORDER BY created_at DESC, kp_ref",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(KeyPackageInfo {
                kp_ref: r.get(0)?,
                coordinator_pubkey: r.get(1)?,
                is_last_resort: r.get::<_, i64>(2)? != 0,
                consumed: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forgets a key package. An invitation made with it can no longer be
    /// opened on this device. Returns whether there was one.
    pub fn delete_key_package(&self, kp_ref: &str) -> Result<bool, StoreError> {
        let gone = self.conn.execute(
            "DELETE FROM key_packages WHERE kp_ref = ?1",
            params![kp_ref],
        )?;
        Ok(gone > 0)
    }

    /// Forgets the one-use key packages for a coordinator that an accepted
    /// invitation has used up. Returns how many there were.
    pub fn delete_used_key_packages(&self, coordinator_pubkey: &str) -> Result<usize, StoreError> {
        Ok(self.conn.execute(
            "DELETE FROM key_packages
             WHERE coordinator_pubkey = ?1 AND consumed = 1 AND is_last_resort = 0",
            params![coordinator_pubkey.to_ascii_lowercase()],
        )?)
    }

    /// The last-resort key package on a coordinator that the person chose
    /// to leave with the device that published it, by its reference.
    pub fn key_package_left_elsewhere(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<Option<String>, StoreError> {
        let key = format!(
            "kp_left_elsewhere:{}",
            coordinator_pubkey.to_ascii_lowercase()
        );
        Ok(self
            .get_kv(&key)?
            .and_then(|raw| String::from_utf8(raw).ok()))
    }

    /// Notes that choice; it holds for that package and no later one.
    pub fn set_key_package_left_elsewhere(
        &self,
        coordinator_pubkey: &str,
        kp_ref: &str,
    ) -> Result<(), StoreError> {
        let key = format!(
            "kp_left_elsewhere:{}",
            coordinator_pubkey.to_ascii_lowercase()
        );
        self.set_kv(&key, kp_ref.as_bytes())
    }

    pub fn mark_key_package_consumed(&self, kp_ref: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE key_packages SET consumed = 1 WHERE kp_ref = ?1",
            params![kp_ref],
        )?;
        Ok(())
    }

    pub fn upsert_welcome(&self, w: &WelcomeRecord) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO welcomes
             (coordinator_pubkey, kp_ref, at_ms, after_cursor, welcome_b64, status, gid, sender_pk, group_name, member_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                w.coordinator.to_ascii_lowercase(),
                w.kp_ref,
                w.at_ms,
                w.after_cursor,
                w.welcome_b64,
                w.status,
                w.gid,
                w.sender_pk,
                w.group_name,
                w.member_count.map(|n| n as i64),
            ],
        )?;
        Ok(())
    }

    /// Writes down what a pending welcome says about its group. One that
    /// has been answered keeps what it had.
    pub fn set_welcome_preview(
        &self,
        w: &WelcomeRecord,
        gid: &str,
        sender_pk: Option<&str>,
        group_name: Option<&str>,
        member_count: usize,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE welcomes SET gid = ?1, sender_pk = ?2, group_name = ?3, member_count = ?4
             WHERE coordinator_pubkey = ?5 AND kp_ref = ?6 AND at_ms = ?7 AND status = 'pending'",
            params![
                gid,
                sender_pk.map(str::to_ascii_lowercase),
                group_name,
                member_count as i64,
                w.coordinator.to_ascii_lowercase(),
                w.kp_ref,
                w.at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn set_welcome_status(
        &self,
        coordinator: &str,
        kp_ref: &str,
        at_ms: i64,
        status: &str,
        gid: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE welcomes SET status = ?1, gid = COALESCE(?2, gid)
             WHERE coordinator_pubkey = ?3 AND kp_ref = ?4 AND at_ms = ?5",
            params![status, gid, coordinator.to_ascii_lowercase(), kp_ref, at_ms],
        )?;
        Ok(())
    }

    pub fn pending_welcomes(&self) -> Result<Vec<WelcomeRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT coordinator_pubkey, kp_ref, at_ms, after_cursor, welcome_b64, status, gid, sender_pk, group_name, member_count
             FROM welcomes WHERE status = 'pending' ORDER BY at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(WelcomeRecord {
                coordinator: r.get(0)?,
                kp_ref: r.get(1)?,
                at_ms: r.get(2)?,
                after_cursor: r.get(3)?,
                welcome_b64: r.get(4)?,
                status: r.get(5)?,
                gid: r.get(6)?,
                sender_pk: r.get(7)?,
                group_name: r.get(8)?,
                member_count: r
                    .get::<_, Option<i64>>(9)?
                    .and_then(|n| usize::try_from(n).ok()),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn upsert_join_request(&self, j: &JoinRequestRecord) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO join_requests
             (coordinator_pubkey, gid, requester_pk, at_ms, kp_ref, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                j.coordinator.to_ascii_lowercase(),
                j.gid,
                j.requester_pk.to_ascii_lowercase(),
                j.at_ms,
                j.kp_ref,
                j.status,
            ],
        )?;
        Ok(())
    }

    pub fn set_join_request_status(
        &self,
        coordinator: &str,
        gid: &str,
        requester_pk: &str,
        at_ms: i64,
        status: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE join_requests SET status = ?1
             WHERE coordinator_pubkey = ?2 AND gid = ?3 AND requester_pk = ?4 AND at_ms = ?5",
            params![
                status,
                coordinator.to_ascii_lowercase(),
                gid,
                requester_pk.to_ascii_lowercase(),
                at_ms
            ],
        )?;
        Ok(())
    }

    pub fn answered_join_requests_count(&self) -> Result<usize, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM join_requests WHERE status != 'pending'",
            [],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as usize)
    }

    pub fn dismiss_answered_join_requests(&self) -> Result<usize, StoreError> {
        let deleted = self
            .conn
            .execute("DELETE FROM join_requests WHERE status != 'pending'", [])?;
        Ok(deleted)
    }

    pub fn pending_join_requests(&self) -> Result<Vec<JoinRequestRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT coordinator_pubkey, gid, requester_pk, at_ms, kp_ref, status
             FROM join_requests WHERE status = 'pending' ORDER BY at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(JoinRequestRecord {
                coordinator: r.get(0)?,
                gid: r.get(1)?,
                requester_pk: r.get(2)?,
                at_ms: r.get(3)?,
                kp_ref: r.get(4)?,
                status: r.get(5)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn add_ack(&self, ack: &AckRecord) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO acks (coordinator_pubkey, kind, gid, ref_id, at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                ack.coordinator.to_ascii_lowercase(),
                ack.kind,
                ack.gid,
                ack.ref_id,
                ack.at_ms
            ],
        )?;
        Ok(())
    }

    pub fn acks(&self, coordinator: &str, kind: &str) -> Result<Vec<AckRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT coordinator_pubkey, kind, gid, ref_id, at_ms
             FROM acks WHERE coordinator_pubkey = ?1 AND kind = ?2",
        )?;
        let rows = stmt.query_map(params![coordinator.to_ascii_lowercase(), kind], |r| {
            Ok(AckRecord {
                coordinator: r.get(0)?,
                kind: r.get(1)?,
                gid: r.get(2)?,
                ref_id: r.get(3)?,
                at_ms: r.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn remove_ack(&self, ack: &AckRecord) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM acks WHERE coordinator_pubkey = ?1 AND kind = ?2 AND gid = ?3 AND ref_id = ?4 AND at_ms = ?5",
            params![
                ack.coordinator.to_ascii_lowercase(),
                ack.kind,
                ack.gid,
                ack.ref_id,
                ack.at_ms
            ],
        )?;
        Ok(())
    }

    // ---- Profiles & Folders & Media Cache

    pub fn upsert_profile(
        &self,
        pubkey: &str,
        details: &ProfileDetails,
        updated_at: i64,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO profiles (pubkey, name, display_name, picture, about, nip05, lud16, updated_at, banner)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(pubkey) DO UPDATE SET
               name = excluded.name,
               display_name = excluded.display_name,
               picture = excluded.picture,
               about = excluded.about,
               nip05 = excluded.nip05,
               lud16 = excluded.lud16,
               updated_at = excluded.updated_at,
               banner = excluded.banner",
            params![
                pubkey.to_ascii_lowercase(),
                details.name,
                details.display_name,
                details.picture,
                details.about,
                details.nip05,
                details.lud16,
                updated_at,
                details.banner
            ],
        )?;
        Ok(())
    }

    pub fn profile(&self, pubkey: &str) -> Result<Option<ProfileRecord>, StoreError> {
        self.conn
            .query_row(
                "SELECT pubkey, name, display_name, picture, about, nip05, lud16, updated_at, banner
                 FROM profiles WHERE pubkey = ?1",
                params![pubkey.to_ascii_lowercase()],
                |r| {
                    Ok(ProfileRecord {
                        pubkey: r.get(0)?,
                        details: ProfileDetails {
                            name: r.get(1)?,
                            display_name: r.get(2)?,
                            picture: r.get(3)?,
                            about: r.get(4)?,
                            nip05: r.get(5)?,
                            lud16: r.get(6)?,
                            banner: r.get(8)?,
                            ..Default::default()
                        },
                        updated_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn profiles(&self) -> Result<HashMap<String, ProfileRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT pubkey, name, display_name, picture, about, nip05, lud16, updated_at, banner FROM profiles",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ProfileRecord {
                pubkey: r.get(0)?,
                details: ProfileDetails {
                    name: r.get(1)?,
                    display_name: r.get(2)?,
                    picture: r.get(3)?,
                    about: r.get(4)?,
                    nip05: r.get(5)?,
                    lud16: r.get(6)?,
                    banner: r.get(8)?,
                    ..Default::default()
                },
                updated_at: r.get(7)?,
            })
        })?;
        let mut map = HashMap::new();
        for r in rows {
            let p = r?;
            map.insert(p.pubkey.clone(), p);
        }
        Ok(map)
    }

    pub fn load_folders(&self) -> Result<FolderDoc, StoreError> {
        match self.get_kv("folders_doc")? {
            Some(bytes) => {
                let s = String::from_utf8(bytes).unwrap_or_default();
                Ok(FolderDoc::decode(&s))
            }
            None => Ok(FolderDoc::default()),
        }
    }

    pub fn save_folders(&self, doc: &FolderDoc) -> Result<(), StoreError> {
        self.set_kv("folders_doc", doc.encode().as_bytes())
    }

    pub fn load_md_config(&self) -> Result<StoredMdConfig, StoreError> {
        match self.get_kv("md.config")? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            None => Ok(StoredMdConfig::default()),
        }
    }

    pub fn save_md_config(&self, cfg: &StoredMdConfig) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(cfg).unwrap_or_default();
        self.set_kv("md.config", &bytes)
    }

    pub fn save_media_cache(&self, key_hex: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        self.media_cache().save(key_hex, bytes)
    }

    pub fn load_media_cache(&self, key_hex: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.media_cache().load(key_hex)
    }

    fn set_kv(&self, key: &str, val: &[u8]) -> Result<(), StoreError> {
        let enc = self.seal(KV_VALUE.at(&[key]), val)?;
        self.conn.execute(
            "INSERT INTO kv (key, val_enc) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET val_enc = excluded.val_enc",
            params![key, enc],
        )?;
        Ok(())
    }

    fn get_kv(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let enc: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT val_enc FROM kv WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()?;
        match enc {
            Some(b) => self.open_blob(KV_VALUE.at(&[key]), &b).map(Some),
            None => Ok(None),
        }
    }

    // ---- Backup Export & Import

    pub fn export_backup(
        &self,
        include_messages: bool,
        app_version: &str,
        now_ms: i64,
    ) -> Result<BackupDocument, StoreError> {
        let auth = self
            .load_account_auth()?
            .ok_or_else(|| StoreError::Invalid("No active account to export".into()))?;
        let (owner_pk, acct_kind, signer_json) = match &auth {
            StoredAccountAuth::Local { secret } => {
                let keys = NostrKeys::from_secret_bytes(*secret)
                    .map_err(|e| StoreError::Crypto(e.to_string()))?;
                let pk = keys.public_key_hex().to_string();
                let sig = json!({ "key": keys.secret_hex() });
                (pk, "nsec".to_string(), sig)
            }
            StoredAccountAuth::Nip46(cfg) => {
                let sig = json!({
                    "kind": "nip46",
                    "signerPubkey": cfg.signer_pubkey,
                    "relays": cfg.relays,
                });
                (cfg.user_pubkey.clone(), "nip46".to_string(), sig)
            }
        };
        let account_id = format!("hushroom-{}", &owner_pk[..12.min(owner_pk.len())]);
        let mut acct_raw = Map::new();
        acct_raw.insert("id".into(), Value::String(account_id.clone()));
        acct_raw.insert("type".into(), Value::String(acct_kind.clone()));
        acct_raw.insert("pubkey".into(), Value::String(owner_pk.clone()));
        acct_raw.insert("signer".into(), signer_json);

        let coordinators: Vec<BackupCoordinator> = self
            .coordinators()?
            .into_iter()
            .map(|c| BackupCoordinator {
                id: format!("coord-{}", &c.pubkey[..12.min(c.pubkey.len())]),
                pubkey: c.pubkey,
                label: c.label,
                relays: c.relays,
                is_default: c.is_default,
                created_at: c.created_at,
                raw: Map::new(),
            })
            .collect();

        let mut sc_groups = BTreeMap::new();
        let mut groups = Vec::new();
        for g in self.groups()? {
            let (ts_bytes, extras) = decode_state_envelope(&g.state_bytes).map_err(|e| {
                StoreError::Invalid(format!("Failed to decode group {}: {e}", g.gid))
            })?;
            let state_envelope = encode_state_envelope(&ts_bytes, &extras);
            sc_groups.insert(
                g.gid.clone(),
                BackupGroupExtension {
                    extras: B64.encode(&state_envelope),
                    extra: Map::new(),
                },
            );
            let meta_map = g.metadata.as_ref().map(|m| {
                let mut map = Map::new();
                map.insert("name".into(), Value::String(m.name.clone()));
                if let Some(desc) = &m.description {
                    map.insert("description".into(), Value::String(desc.clone()));
                }
                map.insert("admins".into(), json!(m.admin_pubkeys));
                if let Some(icon) = &m.icon {
                    map.insert("icon".into(), Value::String(icon.clone()));
                }
                if let Some(url) = &m.image_url {
                    map.insert("imageUrl".into(), Value::String(url.clone()));
                }
                map
            });
            let msgs = if include_messages {
                self.messages(&g.gid)?
                    .into_iter()
                    .map(|m| BackupMessage {
                        cursor: m.cursor,
                        created_at: m.at_ms,
                        direction: m.direction,
                        sender: m.sender,
                        id: m.event_id,
                        kind: m.kind,
                        tags: m.tags,
                        content: m.content,
                        media_key_base64: m.media_key.map(|mk| B64.encode(mk)),
                        raw: Map::new(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            groups.push(BackupGroup {
                id: g.gid,
                coordinator_key: g.coordinator_pubkey,
                created_at: g.created_at,
                state_base64: B64.encode(&ts_bytes),
                last_cursor: g.last_cursor,
                fetch_cursor: g.fetch_cursor,
                join_epoch: g.join_epoch.to_string(),
                status: Some(g.status),
                metadata: meta_map,
                epoch_fingerprints: BTreeMap::new(),
                messages: msgs,
                raw: Map::new(),
            });
        }

        let md_backup = self
            .load_md_config()
            .ok()
            .filter(|c| c.enabled)
            .and_then(|c| {
                let conn = c.connection_string.clone()?;
                let mut extra = Map::new();
                if !c.dek_hex.is_empty() {
                    extra.insert("dekHex".into(), Value::String(c.dek_hex));
                }
                Some(crate::codec::backup::MultiDeviceBackup {
                    connection: conn,
                    blossom_servers: c.servers,
                    extra,
                })
            });

        Ok(BackupDocument {
            manifest: BackupManifest {
                magic: BACKUP_MAGIC.to_string(),
                schema_version: SCHEMA_VERSION,
                created_at: now_ms,
                app_version: app_version.to_string(),
                owner_pubkey: owner_pk.to_string(),
                include_messages,
                extra: Map::new(),
            },
            accounts: vec![BackupAccount {
                id: account_id.clone(),
                kind: acct_kind,
                pubkey: owner_pk.clone(),
                raw: acct_raw,
            }],
            active_account_id: Some(account_id),
            coordinators,
            groups,
            extension: Some(BackupExtension {
                format_version: 1,
                multi_device: md_backup,
                groups: sc_groups,
                extra: Map::new(),
            }),
            extra: Map::new(),
        })
    }

    pub fn import_backup(
        &self,
        doc: &BackupDocument,
        secret_override: Option<&NostrKeys>,
        now_ms: i64,
    ) -> Result<NostrKeys, StoreError> {
        let keys = match secret_override {
            Some(k) => k.clone(),
            None => extract_keys_from_backup(doc)?,
        };
        self.set_account(&keys, now_ms / 1000)?;
        self.whole(|| self.take_backup(doc, keys.public_key_hex(), now_ms, TakenInto::NewStore))?;
        Ok(keys)
    }

    /// Merges coordinators, groups, and messages from a backup document into
    /// the existing store without touching the account identity. Message
    /// insertion is `INSERT OR IGNORE`, so re-importing the same backup is
    /// idempotent. A group this store already holds takes the backup's
    /// state only when the backup is at a later epoch: an older or equal
    /// one would put the group's keys back where they were, and what was
    /// sent since could no longer be read (Cordn multi-device section 8,
    /// never downgrade). Returns counts for user-facing confirmation.
    ///
    /// The same holds for what the person set on this device. A backup does
    /// not say when each of its settings was made, so a coordinator held
    /// here keeps its name, its relays and whether it is the default, and
    /// the pairing with other devices stays as it was last set here, turned
    /// off included. Coordinators the store does not hold are added.
    ///
    /// The merge is whole or not made: a backup with a group that cannot be
    /// read changes nothing.
    pub fn merge_backup(
        &self,
        doc: &BackupDocument,
        own_pk: &str,
        now_ms: i64,
    ) -> Result<BackupMergeStats, StoreError> {
        self.whole(|| self.take_backup(doc, own_pk, now_ms, TakenInto::AccountInUse))
    }

    /// Runs `work` so that everything it writes is kept, or none of it.
    fn whole<T>(&self, work: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
        // Dropped without a commit, as when `work` fails, it rolls back.
        let writes = self.conn.unchecked_transaction()?;
        let done = work()?;
        writes.commit()?;
        Ok(done)
    }

    /// Drops the records of this account's own commits in `gid` whose fate
    /// is open. They say which state to go back to, or on to, from the
    /// state the group stood on when they were made; once the group stands
    /// on a state from somewhere else they describe nothing, and acting on
    /// one would put the group back on keys it has left.
    ///
    /// A commit that landed or lost changes no state any more. Its record
    /// stays: one that landed may still owe the invitation it was made for.
    fn forget_open_commits(&self, gid: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM pending_commits WHERE gid = ?1 AND status IN (?2, ?3)",
            params![gid, commit_status::PENDING, commit_status::WITHDRAWN],
        )?;
        Ok(())
    }

    fn take_backup(
        &self,
        doc: &BackupDocument,
        own_pk: &str,
        now_ms: i64,
        into: TakenInto,
    ) -> Result<BackupMergeStats, StoreError> {
        let own_pk = own_pk.to_ascii_lowercase();
        let mut stats = BackupMergeStats::default();
        let held_coordinators: HashSet<String> = match into {
            TakenInto::NewStore => HashSet::new(),
            TakenInto::AccountInUse => self
                .coordinators()?
                .into_iter()
                .map(|held| held.pubkey.to_ascii_lowercase())
                .collect(),
        };
        for c in &doc.coordinators {
            if held_coordinators.contains(&c.pubkey.to_ascii_lowercase()) {
                continue;
            }
            self.upsert_coordinator(&CoordinatorRecord {
                pubkey: c.pubkey.clone(),
                label: c.label.clone(),
                relays: c.relays.clone(),
                // The default this device already has stays the default.
                is_default: c.is_default && held_coordinators.is_empty(),
                created_at: c.created_at,
                relays_pinned: !c.relays.is_empty(),
                last_ok_at: None,
                last_error: None,
            })?;
            stats.coordinators += 1;
        }
        self.ensure_default_coordinators(now_ms)?;

        let mut seen_groups = HashSet::new();
        for g in &doc.groups {
            if !seen_groups.insert(g.id.clone()) || g.state_base64.trim().is_empty() {
                continue;
            }
            let ts_bytes = B64
                .decode(&g.state_base64)
                .map_err(|e| StoreError::Invalid(format!("Invalid group stateBase64: {e}")))?;
            let extras = doc
                .extension
                .as_ref()
                .and_then(|s| s.groups.get(&g.id))
                .and_then(|eg| B64.decode(&eg.extras).ok())
                .and_then(|env| decode_state_envelope(&env).ok())
                .map(|(_, e)| e);
            let group = if let Some(ext) = extras {
                let merged = encode_state_envelope(&ts_bytes, &ext);
                CordnGroup::restore_snapshot(&merged).map_err(|e| {
                    StoreError::Invalid(format!("Failed to restore group {}: {e}", g.id))
                })?
            } else {
                CordnGroup::from_ts_mls_client_state(&ts_bytes, &BTreeMap::new())
                    .or_else(|_| CordnGroup::restore_snapshot(&ts_bytes))
                    .map_err(|e| {
                        StoreError::Invalid(format!("Failed to restore group {}: {e}", g.id))
                    })?
            };
            let held = self.load_group(&g.id)?;
            let held_is_as_far = held
                .as_ref()
                .is_some_and(|held| held.epoch >= group.epoch());
            let members = group.members();
            let other = group.other_member(&own_pk);
            let snap = group.snapshot().map_err(|e| {
                StoreError::Invalid(format!("Failed to snapshot group {}: {e}", g.id))
            })?;
            let meta = group.metadata().or_else(|| {
                g.metadata.as_ref().map(|m| GroupMetadata {
                    name: m
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: m
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    admin_pubkeys: m
                        .get("admins")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    icon: m.get("icon").and_then(Value::as_str).map(str::to_string),
                    image_url: m
                        .get("imageUrl")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    trailing: Vec::new(),
                })
            });
            // The backup's messages are still added below.
            if !held_is_as_far {
                if held.is_some() {
                    self.forget_open_commits(&g.id)?;
                }
                self.save_group(&GroupRecord {
                    gid: g.id.clone(),
                    coordinator_pubkey: g.coordinator_key.to_ascii_lowercase(),
                    epoch: group.epoch(),
                    last_cursor: g.last_cursor,
                    fetch_cursor: g.fetch_cursor,
                    join_epoch: g.join_epoch.parse().unwrap_or(group.epoch()),
                    status: g.status.clone().unwrap_or_else(|| "active".into()),
                    metadata: meta,
                    state_bytes: snap.into(),
                    created_at: g.created_at,
                    unread_count: 0,
                    mention_count: 0,
                    last_read_cursor: 0,
                    member_count: members.len(),
                    other_member: other,
                    behind_cursor: None,
                    branch: None,
                })?;
            }

            stats.groups += 1;
            // Where the group keeps its own state, it has yet to read the
            // stream past its own place in it, and reading is what moves
            // it: a commit is applied as its record is read. A line the
            // backup holds about such a record (a change to the group, a
            // record that could not be read) would make the record look
            // read already and be passed over, leaving the group an epoch
            // behind for good. Those lines come from the read itself.
            let unread_from = held
                .as_ref()
                .filter(|_| held_is_as_far)
                .map(|held| held.fetch_cursor);
            let msgs: Vec<MessageRecord> = g
                .messages
                .iter()
                .filter(|m| {
                    !(m.kind == KIND_SYSTEM && unread_from.is_some_and(|read| m.cursor > read))
                })
                .map(|m| MessageRecord {
                    gid: g.id.clone(),
                    cursor: m.cursor,
                    event_id: m.id.clone(),
                    sender: m.sender.clone(),
                    kind: m.kind,
                    created_at: if m.created_at > 10_000_000_000 {
                        m.created_at / 1000
                    } else {
                        m.created_at
                    },
                    at_ms: if m.created_at > 10_000_000_000 {
                        m.created_at
                    } else {
                        m.created_at * 1000
                    },
                    direction: m.direction.clone(),
                    content: m.content.clone(),
                    tags: m.tags.clone(),
                    media_key: m
                        .media_key_base64
                        .as_deref()
                        .and_then(|s| B64.decode(s).ok()),
                })
                .collect();
            stats.messages += self.insert_messages(&msgs)?;
        }

        // The pairing as it was last set here stays, turned off included.
        let pairing_set_here =
            matches!(into, TakenInto::AccountInUse) && self.get_kv("md.config")?.is_some();
        if let Some(md) = doc
            .extension
            .as_ref()
            .and_then(|s| s.multi_device.as_ref())
            .filter(|_| !pairing_set_here)
        {
            let mut cfg = self.load_md_config().unwrap_or_default();
            cfg.enabled = true;
            if !md.connection.trim().is_empty() {
                cfg.connection_string = Some(md.connection.trim().to_string());
                if let Ok(payload) = crate::md::decode_connection_string(&md.connection) {
                    cfg.d_tag = payload.naddr.identifier;
                    cfg.eph_hex = payload.ephemeral_private_key_hex;
                    cfg.relays = payload.naddr.relays;
                }
            }
            if !md.blossom_servers.is_empty() {
                cfg.servers = md.blossom_servers.clone();
            }
            if let Some(dek) = md.extra.get("dekHex").and_then(Value::as_str)
                && dek.len() == 64
            {
                cfg.dek_hex = dek.to_string();
            }
            self.save_md_config(&cfg)?;
        }

        Ok(stats)
    }
}

/// What a backup is taken into.
#[derive(Clone, Copy)]
enum TakenInto {
    /// A store made for it, at sign-in: everything in the backup is taken.
    NewStore,
    /// An account in use: what was set here and what is further on here
    /// stays.
    AccountInUse,
}

/// Counts of records merged from a backup document, for user-facing confirmation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupMergeStats {
    pub coordinators: usize,
    pub groups: usize,
    pub messages: usize,
}

fn extract_keys_from_backup(doc: &BackupDocument) -> Result<NostrKeys, StoreError> {
    let preferred = doc.active_account_id.as_deref();
    let ordered = doc
        .accounts
        .iter()
        .filter(|a| preferred == Some(a.id.as_str()))
        .chain(doc.accounts.iter());
    for acct in ordered {
        if let Some(secret) = acct
            .raw
            .get("signer")
            .and_then(Value::as_object)
            .and_then(|s| s.get("key"))
            .and_then(Value::as_str)
            && let Ok(keys) = NostrKeys::parse_secret(secret)
        {
            return Ok(keys);
        }
    }
    Err(StoreError::Invalid(
        "Backup does not contain an nsec signing key; enter your secret key to restore".into(),
    ))
}

fn parse_metadata_json(s: &str) -> Option<GroupMetadata> {
    let o: Map<String, Value> = serde_json::from_str(s).ok()?;
    Some(GroupMetadata {
        name: o
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        description: o
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string),
        admin_pubkeys: o
            .get("admins")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        icon: o.get("icon").and_then(Value::as_str).map(str::to_string),
        image_url: o
            .get("imageUrl")
            .and_then(Value::as_str)
            .map(str::to_string),
        trailing: Vec::new(),
    })
}

pub struct MediaCache {
    root: PathBuf,
    master_key: Zeroizing<[u8; 32]>,
}

impl MediaCache {
    /// The file's name: the hex digits of `key_hex`, the SHA-256 of what
    /// the file holds.
    fn file_name(key_hex: &str) -> String {
        key_hex
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect::<String>()
    }

    fn path_for(&self, name: &str) -> PathBuf {
        self.root.join("media").join(name)
    }

    /// Keeps `bytes`, sealed bound to the file's name.
    pub fn save(&self, key_hex: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        let name = Self::file_name(key_hex);
        let path = self.path_for(&name);
        let sealed = seal_with_key(&self.master_key, MEDIA_FILE.at(&[&name]), bytes)?;
        fs::write(&path, sealed)?;
        Ok(path)
    }

    /// What was kept under `key_hex`. A file sealed before files were bound
    /// to their name is taken only when what it holds has the hash it is
    /// named for, so a file put in another's place is refused either way.
    pub fn load(&self, key_hex: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let name = Self::file_name(key_hex);
        let path = self.path_for(&name);
        if !path.is_file() {
            return Ok(None);
        }
        let sealed = fs::read(&path)?;
        let cipher = cipher_for(&self.master_key)?;
        if let Some(plain) = open_bound(&cipher, MEDIA_FILE.at(&[&name]), &sealed) {
            return Ok(Some(plain));
        }
        open_unbound(&cipher, &sealed)
            .filter(|plain| hex::encode(Sha256::digest(plain)).eq_ignore_ascii_case(&name))
            .map(Some)
            .ok_or_else(not_opened)
    }
}

// ---- Sealing
//
// A value is sealed with AES-256-GCM under the master key, with where it is
// kept (its table, its column and its row's key) as associated data, so that
// it opens there and nowhere else: one group's state copied into another
// group's row, or a message's text into another message, does not open. On
// disk that is `BOUND`, the 12-byte nonce, then the ciphertext and its tag.
//
// Before that a value was the nonce and the ciphertext alone, sealed with no
// associated data. The first start that finds such a database seals each of
// its values again in place (`CordnStore::bind_sealed_values`); the checks of
// the saved account before the store opens read either form.

/// The first byte of a value sealed bound to its place.
const BOUND: u8 = 1;
const NONCE_LEN: usize = 12;

/// The `PRAGMA user_version` from which every value in the database is
/// sealed bound to its place, and one sealed before is refused.
const VALUES_BOUND: i64 = 1;

/// A column of sealed values, and the columns that name a row of its table.
struct SealedColumn {
    table: &'static str,
    column: &'static str,
    key: &'static [&'static str],
}

impl SealedColumn {
    /// The place of the value in the row whose key is `row`, given in the
    /// order of `self.key`.
    fn at<'a>(&'static self, row: &'a [&'a str]) -> Place<'a> {
        debug_assert_eq!(row.len(), self.key.len(), "{}.{}", self.table, self.column);
        Place { column: self, row }
    }
}

static ACCOUNT_SECRET: SealedColumn = SealedColumn {
    table: "accounts",
    column: "secret_enc",
    key: &["id"],
};
static GROUP_STATE: SealedColumn = SealedColumn {
    table: "groups",
    column: "state_enc",
    key: &["gid"],
};
static MESSAGE_CONTENT: SealedColumn = SealedColumn {
    table: "messages",
    column: "content_enc",
    key: &["gid", "event_id"],
};
static MESSAGE_TAGS: SealedColumn = SealedColumn {
    table: "messages",
    column: "tags_enc",
    key: &["gid", "event_id"],
};
static MESSAGE_MEDIA_KEY: SealedColumn = SealedColumn {
    table: "messages",
    column: "media_key_enc",
    key: &["gid", "event_id"],
};
static ECHO_CONTENT: SealedColumn = SealedColumn {
    table: "outbound_echoes",
    column: "content_enc",
    key: &["sealed_b64"],
};
static ECHO_TAGS: SealedColumn = SealedColumn {
    table: "outbound_echoes",
    column: "tags_enc",
    key: &["sealed_b64"],
};
static ECHO_MEDIA_KEY: SealedColumn = SealedColumn {
    table: "outbound_echoes",
    column: "media_key_enc",
    key: &["sealed_b64"],
};
static COMMIT_PRE_STATE: SealedColumn = SealedColumn {
    table: "pending_commits",
    column: "pre_state_enc",
    key: &["gid", "sealed_b64"],
};
static COMMIT_POST_STATE: SealedColumn = SealedColumn {
    table: "pending_commits",
    column: "post_state_enc",
    key: &["gid", "sealed_b64"],
};
static COMMIT_FOLLOWUP: SealedColumn = SealedColumn {
    table: "pending_commits",
    column: "followup_enc",
    key: &["gid", "sealed_b64"],
};
static KEY_PACKAGE_PRIVATE: SealedColumn = SealedColumn {
    table: "key_packages",
    column: "priv_enc",
    key: &["kp_ref"],
};
static KV_VALUE: SealedColumn = SealedColumn {
    table: "kv",
    column: "val_enc",
    key: &["key"],
};
/// A file of the media cache, named for the hash of what it holds. Not a
/// table: the name stands for the place all the same.
static MEDIA_FILE: SealedColumn = SealedColumn {
    table: "media",
    column: "file",
    key: &["name"],
};

/// Every column of the database that holds sealed values.
static SEALED_COLUMNS: [&SealedColumn; 13] = [
    &ACCOUNT_SECRET,
    &GROUP_STATE,
    &MESSAGE_CONTENT,
    &MESSAGE_TAGS,
    &MESSAGE_MEDIA_KEY,
    &ECHO_CONTENT,
    &ECHO_TAGS,
    &ECHO_MEDIA_KEY,
    &COMMIT_PRE_STATE,
    &COMMIT_POST_STATE,
    &COMMIT_FOLLOWUP,
    &KEY_PACKAGE_PRIVATE,
    &KV_VALUE,
];

/// Where a sealed value is kept.
#[derive(Clone, Copy)]
struct Place<'a> {
    column: &'static SealedColumn,
    row: &'a [&'a str],
}

impl Place<'_> {
    /// The table, the column and each part of the row's key, each after its
    /// length, so that no two places give the same bytes.
    fn associated_data(&self) -> Vec<u8> {
        let mut out = b"hushroom store 1".to_vec();
        let parts = [self.column.table, self.column.column]
            .into_iter()
            .chain(self.row.iter().copied());
        for part in parts {
            out.extend_from_slice(&(part.len() as u64).to_be_bytes());
            out.extend_from_slice(part.as_bytes());
        }
        out
    }
}

fn cipher_for(master_key: &[u8; 32]) -> Result<Aes256Gcm, StoreError> {
    Aes256Gcm::new_from_slice(master_key).map_err(|e| StoreError::Crypto(e.to_string()))
}

fn seal_with_key(
    master_key: &[u8; 32],
    place: Place<'_>,
    plain: &[u8],
) -> Result<Vec<u8>, StoreError> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let aad = place.associated_data();
    let ct = cipher_for(master_key)?
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plain,
                aad: &aad,
            },
        )
        .map_err(|e| StoreError::Crypto(e.to_string()))?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
    out.push(BOUND);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// The value sealed bound to `place`; `None` for anything else, a value
/// sealed for another place or before values were bound included.
fn open_bound(cipher: &Aes256Gcm, place: Place<'_>, sealed: &[u8]) -> Option<Vec<u8>> {
    let rest = sealed.strip_prefix(&[BOUND])?;
    if rest.len() < NONCE_LEN {
        return None;
    }
    let (nonce, ct) = rest.split_at(NONCE_LEN);
    let aad = place.associated_data();
    cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
        .ok()
}

/// A value sealed before values were bound to their place.
fn open_unbound(cipher: &Aes256Gcm, sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < NONCE_LEN {
        return None;
    }
    let (nonce, ct) = sealed.split_at(NONCE_LEN);
    cipher.decrypt(Nonce::from_slice(nonce), ct).ok()
}

fn not_opened() -> StoreError {
    StoreError::Crypto("decryption failed".into())
}

/// Opens a value of a store whose values are all bound to their place.
fn open_with_key(
    master_key: &[u8; 32],
    place: Place<'_>,
    sealed: &[u8],
) -> Result<Vec<u8>, StoreError> {
    open_bound(&cipher_for(master_key)?, place, sealed).ok_or_else(not_opened)
}

/// Opens a value bound to `place`, or one sealed before values were bound:
/// only for the checks made of a database before the store binds its
/// values, which are not where what it holds is read.
fn open_bound_or_earlier(
    master_key: &[u8; 32],
    place: Place<'_>,
    sealed: &[u8],
) -> Result<Vec<u8>, StoreError> {
    let cipher = cipher_for(master_key)?;
    open_bound(&cipher, place, sealed)
        .or_else(|| open_unbound(&cipher, sealed))
        .ok_or_else(not_opened)
}

pub fn normalize_http_urls(urls: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in urls {
        let trimmed = raw.trim().trim_end_matches('/');
        let candidate = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            trimmed.to_string()
        } else if !trimmed.is_empty() && !trimmed.contains("://") && trimmed.contains('.') {
            format!("https://{trimmed}")
        } else {
            continue;
        };
        if url::Url::parse(&candidate).is_ok() && seen.insert(candidate.clone()) {
            out.push(candidate);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_keeps_its_banner_about_and_nip05() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let details = ProfileDetails {
            name: Some("liminal".into()),
            about: Some("Builds things.".into()),
            nip05: Some("liminal@nostr4.social".into()),
            banner: Some("https://example.com/banner.png".into()),
            ..Default::default()
        };
        store.upsert_profile("ABCD", &details, 7).unwrap();
        let kept = store.profile("abcd").unwrap().unwrap().details;
        assert_eq!(kept.about.as_deref(), Some("Builds things."));
        assert_eq!(kept.nip05.as_deref(), Some("liminal@nostr4.social"));
        assert_eq!(
            kept.banner.as_deref(),
            Some("https://example.com/banner.png")
        );
        assert_eq!(store.profiles().unwrap()["abcd"].details, kept);
        // A profile without one loses the banner it had.
        store
            .upsert_profile("abcd", &ProfileDetails::default(), 8)
            .unwrap();
        assert_eq!(store.profile("abcd").unwrap().unwrap().details.banner, None);
    }

    #[test]
    fn a_profiles_table_from_before_banners_gains_the_column() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        store
            .conn
            .execute("ALTER TABLE profiles DROP COLUMN banner", [])
            .unwrap();
        drop(store);
        let store = CordnStore::open(dir.path()).unwrap();
        let details = ProfileDetails {
            banner: Some("https://example.com/b.png".into()),
            ..Default::default()
        };
        store.upsert_profile("ab", &details, 1).unwrap();
        assert_eq!(store.profile("ab").unwrap().unwrap().details, details);
    }

    #[test]
    fn store_persists_call_server_settings() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        // defaults: seeded with the known public instances, active = first
        let seeded = store.call_servers().unwrap();
        assert!(seeded.iter().any(|u| u.contains("hushwire.exe.xyz")));
        assert!(seeded.iter().any(|u| u.contains("hushwire.hivetalk.org")));
        assert_eq!(store.call_service_active().unwrap(), seeded[0]);
        // custom server round-trips and can become active
        let mut list = seeded.clone();
        list.push("https://hushwire.example.com".into());
        store.set_call_servers(&list).unwrap();
        store
            .set_call_service_active("https://hushwire.example.com/")
            .unwrap();
        // trailing slash is normalized off the active service
        assert_eq!(
            store.call_service_active().unwrap(),
            "https://hushwire.example.com"
        );
        // clearing the active override falls back to the first configured server
        store.set_call_service_active("").unwrap();
        assert_eq!(store.call_service_active().unwrap(), list[0]);
    }

    /// A folder as 0.0.7 left it: the same store, its database under the
    /// earlier name.
    fn folder_of_an_earlier_release(servers: &[String]) -> tempfile::TempDir {
        use crate::device_key::{DATABASE, DATABASE_BEFORE};
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        store.set_call_servers(servers).unwrap();
        drop(store);
        fs::rename(dir.path().join(DATABASE), dir.path().join(DATABASE_BEFORE)).unwrap();
        dir
    }

    #[test]
    fn a_database_under_its_earlier_name_is_opened_where_it_is() {
        use crate::device_key::{DATABASE, DATABASE_BEFORE};
        let servers = vec!["https://calls.example.com".to_owned()];
        let dir = folder_of_an_earlier_release(&servers);

        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(store.call_servers().unwrap(), servers);
        drop(store);
        // Opening it made no second, empty database beside it.
        assert!(dir.path().join(DATABASE_BEFORE).is_file());
        assert!(!dir.path().join(DATABASE).exists());
    }

    #[test]
    fn a_database_is_given_its_name_once_and_keeps_what_it_held() {
        use crate::device_key::{DATABASE, DATABASE_BEFORE};
        let servers = vec!["https://calls.example.com".to_owned()];
        let dir = folder_of_an_earlier_release(&servers);

        assert!(adopt_database_name(dir.path()).unwrap());
        assert!(dir.path().join(DATABASE).is_file());
        assert!(!dir.path().join(DATABASE_BEFORE).exists());
        assert_eq!(
            CordnStore::open(dir.path())
                .unwrap()
                .call_servers()
                .unwrap(),
            servers
        );
        // A second start finds nothing to do, and so does a new folder.
        assert!(!adopt_database_name(dir.path()).unwrap());
        assert!(!adopt_database_name(tempfile::tempdir().unwrap().path()).unwrap());
    }

    #[test]
    fn a_database_that_was_not_closed_brings_its_last_writes_with_it() {
        use crate::device_key::{DATABASE, DATABASE_BEFORE};
        let servers = vec!["https://calls.example.com".to_owned()];
        // The store is still open while its files are copied, as they would
        // be left by a crash: the last writes are in the file beside it.
        let live = tempfile::tempdir().unwrap();
        let store = CordnStore::open(live.path()).unwrap();
        store.set_call_servers(&servers).unwrap();
        let left = tempfile::tempdir().unwrap();
        let mut beside = 0;
        for ending in ["", "-wal", "-shm"] {
            let from = live.path().join(format!("{DATABASE}{ending}"));
            if from.is_file() {
                let to = left.path().join(format!("{DATABASE_BEFORE}{ending}"));
                fs::copy(&from, to).unwrap();
                beside += usize::from(!ending.is_empty());
            }
        }
        fs::copy(
            live.path().join("master.key"),
            left.path().join("master.key"),
        )
        .unwrap();
        assert_eq!(beside, 2, "the open store has its writes beside it");
        assert!(
            fs::metadata(left.path().join(format!("{DATABASE_BEFORE}-wal")))
                .unwrap()
                .len()
                > 0
        );

        assert!(adopt_database_name(left.path()).unwrap());
        let names: Vec<String> = fs::read_dir(left.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("sqlite3"))
            .collect();
        assert_eq!(names, [DATABASE]);
        assert_eq!(
            CordnStore::open(left.path())
                .unwrap()
                .call_servers()
                .unwrap(),
            servers
        );
        drop(store);
    }

    #[test]
    fn a_database_already_under_its_name_is_not_replaced() {
        use crate::device_key::DATABASE_BEFORE;
        let dir = tempfile::tempdir().unwrap();
        let servers = vec!["https://calls.example.com".to_owned()];
        let store = CordnStore::open(dir.path()).unwrap();
        store.set_call_servers(&servers).unwrap();
        drop(store);
        // Something an earlier build left behind after this one moved on.
        fs::write(dir.path().join(DATABASE_BEFORE), b"an older copy").unwrap();

        assert!(!adopt_database_name(dir.path()).unwrap());
        assert_eq!(
            CordnStore::open(dir.path())
                .unwrap()
                .call_servers()
                .unwrap(),
            servers
        );
        assert_eq!(
            fs::read(dir.path().join(DATABASE_BEFORE)).unwrap(),
            b"an older copy"
        );
    }

    #[test]
    fn a_store_from_before_invitations_were_read_keeps_its_welcomes() {
        let dir = tempfile::tempdir().unwrap();
        let welcome = WelcomeRecord {
            coordinator: "aa".repeat(32),
            kp_ref: "kp-1".into(),
            at_ms: 7,
            after_cursor: Some(3),
            welcome_b64: "AAAA".into(),
            status: "pending".into(),
            gid: None,
            sender_pk: None,
            group_name: None,
            member_count: None,
        };
        {
            let store = CordnStore::open(dir.path()).unwrap();
            store.upsert_welcome(&welcome).unwrap();
            // The table as earlier builds made it.
            store
                .conn
                .execute("ALTER TABLE welcomes DROP COLUMN member_count", [])
                .unwrap();
            assert!(store.pending_welcomes().is_err(), "the column is gone");
        }

        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(store.pending_welcomes().unwrap(), vec![welcome.clone()]);

        store
            .set_welcome_preview(
                &welcome,
                "gid-1",
                Some(&"AB".repeat(32)),
                Some("Builders"),
                4,
            )
            .unwrap();
        let read = store.pending_welcomes().unwrap();
        assert_eq!(read[0].gid.as_deref(), Some("gid-1"));
        assert_eq!(read[0].sender_pk, Some("ab".repeat(32)));
        assert_eq!(read[0].group_name.as_deref(), Some("Builders"));
        assert_eq!(read[0].member_count, Some(4));

        // An answered welcome keeps what it had.
        store
            .set_welcome_status(&welcome.coordinator, "kp-1", 7, "declined", None)
            .unwrap();
        store
            .set_welcome_preview(&welcome, "gid-2", None, None, 9)
            .unwrap();
        let gid: String = store
            .conn
            .query_row("SELECT gid FROM welcomes WHERE kp_ref = 'kp-1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(gid, "gid-1");
    }

    #[test]
    fn store_persists_coordinator_health_and_relay_settings() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let pk = "40".repeat(32);
        store
            .upsert_coordinator(&CoordinatorRecord {
                pubkey: pk.clone(),
                label: "Test".into(),
                relays: vec!["wss://relay.one".into()],
                is_default: true,
                created_at: 100,
                relays_pinned: false,
                last_ok_at: None,
                last_error: None,
            })
            .unwrap();
        store
            .set_coordinator_health(&pk, None, Some("timeout"))
            .unwrap();
        let list = store.coordinators().unwrap();
        assert_eq!(list[0].last_error.as_deref(), Some("timeout"));
        assert!(!list[0].relays_pinned);

        store
            .update_coordinator_relays(&pk, &["wss://relay.two/".into()], true)
            .unwrap();
        store.set_coordinator_health(&pk, Some(500), None).unwrap();
        let list = store.coordinators().unwrap();
        assert_eq!(list[0].relays, vec!["wss://relay.two"]);
        assert!(list[0].relays_pinned);
        assert_eq!(list[0].last_ok_at, Some(500));
        assert_eq!(list[0].last_error, None);

        store
            .set_discovery_relays(&["wss://disc.example/".into()])
            .unwrap();
        assert_eq!(
            store.discovery_relays().unwrap(),
            vec!["wss://disc.example"]
        );

        store
            .set_search_relays(&["wss://search.example/".into()])
            .unwrap();
        assert_eq!(store.search_relays().unwrap(), vec!["wss://search.example"]);

        store
            .set_blossom_servers(&["blossom.example/".into()])
            .unwrap();
        assert_eq!(
            store.blossom_servers().unwrap(),
            vec!["https://blossom.example"]
        );
    }

    #[test]
    fn store_persists_nip46_auth_read_marks_and_dismisses_answered_joins() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = CordnStore::open(dir.path()).unwrap();
            let cfg = Nip46SessionConfig {
                signer_pubkey: "11".repeat(32),
                user_pubkey: "22".repeat(32),
                relays: vec!["wss://relay.nsec.app".into()],
                client_secret: [7u8; 32],
            };
            store.set_nip46_account(&cfg, 1_700_000_000).unwrap();
            assert!(matches!(
                store.load_account_auth().unwrap(),
                Some(StoredAccountAuth::Nip46(loaded)) if loaded == cfg
            ));
            assert!(store.load_account().unwrap().is_none());

            // Group read-mark tracking & raise_read_marks
            let g1 = "0123456789abcdef0123456789abcdef".to_string();
            let group = CordnGroup::create(&g1, &"22".repeat(32), None).unwrap();
            store
                .save_group(&GroupRecord {
                    gid: g1.clone(),
                    coordinator_pubkey: "33".repeat(32),
                    epoch: group.epoch(),
                    last_cursor: 10,
                    fetch_cursor: 10,
                    join_epoch: group.epoch(),
                    status: "active".into(),
                    metadata: None,
                    state_bytes: group.snapshot().unwrap().into(),
                    created_at: 1_700_000_000_000,
                    unread_count: 3,
                    mention_count: 1,
                    last_read_cursor: 4,
                    member_count: 1,
                    other_member: None,
                    behind_cursor: None,
                    branch: None,
                })
                .unwrap();

            let mut marks = BTreeMap::new();
            marks.insert(
                read_marks::key(&g1),
                read_marks::ReadMark {
                    cursor: 10,
                    day: read_marks::day_of(1_700_000_000_000),
                },
            );
            let raised = store.raise_read_marks(&ReadMarksDoc { marks }).unwrap();
            assert_eq!(raised, vec![g1.clone()]);
            let reloaded = store.load_group(&g1).unwrap().unwrap();
            assert_eq!(reloaded.last_read_cursor, 10);
            assert_eq!(reloaded.unread_count, 0);
            assert_eq!(reloaded.mention_count, 0);

            // Join request answered count + bulk dismissal
            for (i, status) in ["pending", "approved", "declined"].iter().enumerate() {
                store
                    .upsert_join_request(&JoinRequestRecord {
                        coordinator: "33".repeat(32),
                        gid: g1.clone(),
                        requester_pk: format!("{i:064x}"),
                        at_ms: 100 + i as i64,
                        kp_ref: None,
                        status: (*status).into(),
                    })
                    .unwrap();
            }
            assert_eq!(store.answered_join_requests_count().unwrap(), 2);
            assert_eq!(store.dismiss_answered_join_requests().unwrap(), 2);
            assert_eq!(store.answered_join_requests_count().unwrap(), 0);
            assert_eq!(store.pending_join_requests().unwrap().len(), 1);
        }
        assert!(can_restore(dir.path()));
    }

    // ---- Values bound to their place

    fn group(gid: &str, state: &[u8]) -> GroupRecord {
        GroupRecord {
            gid: gid.into(),
            coordinator_pubkey: "c0".repeat(32),
            epoch: 1,
            last_cursor: 0,
            fetch_cursor: 0,
            join_epoch: 1,
            status: "active".into(),
            metadata: None,
            state_bytes: state.to_vec().into(),
            created_at: 1,
            unread_count: 0,
            mention_count: 0,
            last_read_cursor: 0,
            member_count: 1,
            other_member: None,
            behind_cursor: None,
            branch: None,
        }
    }

    fn message(gid: &str, event_id: &str, content: &str) -> MessageRecord {
        MessageRecord {
            gid: gid.into(),
            cursor: 1,
            event_id: event_id.into(),
            sender: "ab".repeat(32),
            kind: 9,
            created_at: 1,
            at_ms: 1000,
            direction: "in".into(),
            content: content.into(),
            tags: vec![vec!["t".into(), event_id.into()]],
            media_key: Some(vec![7; 32]),
        }
    }

    fn echo(sealed_b64: &str, content: &str) -> OutboundEchoRecord {
        OutboundEchoRecord {
            sealed_b64: sealed_b64.into(),
            gid: "g".into(),
            event_id: format!("event of {sealed_b64}"),
            kind: 9,
            created_at: 1,
            content: content.into(),
            tags: Vec::new(),
            media_key: None,
        }
    }

    fn commit(sealed_b64: &str) -> PendingCommitRecord {
        PendingCommitRecord {
            gid: "g".into(),
            sealed_b64: sealed_b64.into(),
            pre_epoch: 1,
            pre_state: b"before".to_vec(),
            post_state: b"after".to_vec(),
            status: commit_status::PENDING.into(),
            landed_cursor: None,
            landed_at: None,
            followup: b"owed".to_vec(),
            created_at: 1,
        }
    }

    fn key_package(kp_ref: &str, private: u8) -> KeyPackageRecord {
        KeyPackageRecord {
            kp_ref: kp_ref.into(),
            coordinator_pubkey: "c0".repeat(32),
            kp_bytes: kp_ref.as_bytes().to_vec(),
            priv_bytes: vec![private; 32],
            is_last_resort: false,
            consumed: false,
            created_at: 1,
        }
    }

    /// Copies the sealed value `from` names over the one `to` names, as
    /// someone who can write the database file could. Each is
    /// `(table, column, where)`.
    fn copy_value(store: &CordnStore, from: (&str, &str, &str), to: (&str, &str, &str)) {
        let value: Vec<u8> = store
            .conn
            .query_row(
                &format!("SELECT {} FROM {} WHERE {}", from.1, from.0, from.2),
                [],
                |r| r.get(0),
            )
            .unwrap();
        let changed = store
            .conn
            .execute(
                &format!("UPDATE {} SET {} = ?1 WHERE {}", to.0, to.1, to.2),
                params![value],
            )
            .unwrap();
        assert_eq!(changed, 1, "{to:?} names one row");
    }

    fn value_of(store: &CordnStore, table: &str, column: &str, row: &str) -> Vec<u8> {
        store
            .conn
            .query_row(
                &format!("SELECT {column} FROM {table} WHERE {row}"),
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn seal_the_earlier_way(master_key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; NONCE_LEN];
        rand::rng().fill_bytes(&mut nonce);
        let mut sealed = nonce.to_vec();
        sealed.extend(
            cipher_for(master_key)
                .unwrap()
                .encrypt(Nonce::from_slice(&nonce), plain)
                .unwrap(),
        );
        sealed
    }

    #[test]
    fn a_value_moved_to_another_row_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        store.set_account(&NostrKeys::generate(), 1).unwrap();
        store.save_group(&group("a", b"state of a")).unwrap();
        store.save_group(&group("b", b"state of b")).unwrap();
        store
            .insert_messages(&[message("a", "e1", "one"), message("a", "e2", "two")])
            .unwrap();
        store.record_outbound_echo(&echo("s1", "one")).unwrap();
        store.record_outbound_echo(&echo("s2", "two")).unwrap();
        store.save_pending_commit(&commit("c1")).unwrap();
        store.save_pending_commit(&commit("c2")).unwrap();
        store.save_key_package(&key_package("kp-1", 1)).unwrap();
        store.save_key_package(&key_package("kp-2", 2)).unwrap();
        store
            .set_blossom_servers(&["https://blossom.example.com".into()])
            .unwrap();
        store
            .set_call_servers(&["https://calls.example.com".into()])
            .unwrap();

        // One group's state in the other's row.
        copy_value(
            &store,
            ("groups", "state_enc", "gid = 'a'"),
            ("groups", "state_enc", "gid = 'b'"),
        );
        assert!(store.load_group("b").is_err());
        assert_eq!(
            &**store.load_group("a").unwrap().unwrap().state_bytes,
            b"state of a"
        );

        // One message's text, tags or media key in another message.
        for column in ["content_enc", "tags_enc", "media_key_enc"] {
            let held = value_of(&store, "messages", column, "event_id = 'e2'");
            copy_value(
                &store,
                ("messages", column, "event_id = 'e1'"),
                ("messages", column, "event_id = 'e2'"),
            );
            assert!(store.messages("a").is_err(), "messages.{column}");
            store
                .conn
                .execute(
                    &format!("UPDATE messages SET {column} = ?1 WHERE event_id = 'e2'"),
                    params![held],
                )
                .unwrap();
            assert_eq!(store.messages("a").unwrap().len(), 2);
        }
        // A message whose row was given another key no longer opens either.
        store
            .conn
            .execute("UPDATE messages SET gid = 'b' WHERE event_id = 'e1'", [])
            .unwrap();
        assert!(store.messages("b").is_err());

        copy_value(
            &store,
            ("outbound_echoes", "content_enc", "sealed_b64 = 's1'"),
            ("outbound_echoes", "content_enc", "sealed_b64 = 's2'"),
        );
        assert!(store.take_outbound_echo("s2").is_err());
        assert_eq!(
            store.take_outbound_echo("s1").unwrap().unwrap().content,
            "one"
        );

        for column in ["pre_state_enc", "post_state_enc", "followup_enc"] {
            copy_value(
                &store,
                ("pending_commits", column, "sealed_b64 = 'c1'"),
                ("pending_commits", column, "sealed_b64 = 'c2'"),
            );
            assert!(
                store.pending_commits("g").is_err(),
                "pending_commits.{column}"
            );
            store.delete_pending_commit("g", "c2").unwrap();
            store.save_pending_commit(&commit("c2")).unwrap();
        }

        copy_value(
            &store,
            ("key_packages", "priv_enc", "kp_ref = 'kp-1'"),
            ("key_packages", "priv_enc", "kp_ref = 'kp-2'"),
        );
        assert!(store.load_key_package("kp-2").is_err());
        assert_eq!(
            store.load_key_package("kp-1").unwrap().unwrap().priv_bytes,
            vec![1; 32]
        );

        copy_value(
            &store,
            ("kv", "val_enc", "key = 'blossom_servers'"),
            ("kv", "val_enc", "key = 'call_servers'"),
        );
        assert!(store.call_servers().is_err());
        assert_eq!(
            store.blossom_servers().unwrap(),
            ["https://blossom.example.com"]
        );

        // The account's secret under another row key.
        store
            .conn
            .execute("UPDATE accounts SET id = 'other'", [])
            .unwrap();
        assert!(store.load_account().is_err());
        drop(store);
        assert!(!can_restore(dir.path()));
    }

    #[test]
    fn a_value_moved_to_another_column_or_table_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        store.insert_messages(&[message("a", "e1", "one")]).unwrap();
        copy_value(
            &store,
            ("messages", "tags_enc", "event_id = 'e1'"),
            ("messages", "content_enc", "event_id = 'e1'"),
        );
        assert!(store.messages("a").is_err());

        // The state before a commit and the one after, swapped.
        store.save_pending_commit(&commit("c1")).unwrap();
        let pre = value_of(
            &store,
            "pending_commits",
            "pre_state_enc",
            "sealed_b64 = 'c1'",
        );
        copy_value(
            &store,
            ("pending_commits", "post_state_enc", "sealed_b64 = 'c1'"),
            ("pending_commits", "pre_state_enc", "sealed_b64 = 'c1'"),
        );
        store
            .conn
            .execute(
                "UPDATE pending_commits SET post_state_enc = ?1 WHERE sealed_b64 = 'c1'",
                params![pre],
            )
            .unwrap();
        assert!(store.pending_commits("g").is_err());

        // A group's state in a setting whose key is the same text.
        store.save_group(&group("a", b"state of a")).unwrap();
        store.set_kv("a", b"a setting").unwrap();
        copy_value(
            &store,
            ("groups", "state_enc", "gid = 'a'"),
            ("kv", "val_enc", "key = 'a'"),
        );
        assert!(store.get_kv("a").is_err());
    }

    #[test]
    fn a_media_file_put_in_another_ones_place_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let cache = CordnStore::open(dir.path()).unwrap().media_cache();
        let (one, two) = (b"one picture".to_vec(), b"another picture".to_vec());
        let (one_hash, two_hash) = (
            hex::encode(Sha256::digest(&one)),
            hex::encode(Sha256::digest(&two)),
        );
        let one_path = cache.save(&one_hash, &one).unwrap();
        let two_path = cache.save(&two_hash, &two).unwrap();
        assert_eq!(cache.load(&two_hash).unwrap().unwrap(), two);
        fs::copy(&one_path, &two_path).unwrap();
        assert!(cache.load(&two_hash).is_err());
        assert_eq!(cache.load(&one_hash).unwrap().unwrap(), one);

        // A file written before files were bound to their name opens where
        // what it holds has the hash it is named for, and nowhere else.
        fs::write(&one_path, seal_the_earlier_way(&cache.master_key, &one)).unwrap();
        assert_eq!(cache.load(&one_hash).unwrap().unwrap(), one);
        fs::copy(&one_path, &two_path).unwrap();
        assert!(cache.load(&two_hash).is_err());
    }

    #[test]
    fn a_value_sealed_the_earlier_way_is_refused_once_values_are_bound() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, VALUES_BOUND, "a new store starts bound");
        store.save_group(&group("a", b"state of a")).unwrap();
        // As someone could put back a value from a copy made before.
        let earlier = seal_the_earlier_way(&store.master_key, b"state of a");
        store
            .conn
            .execute(
                "UPDATE groups SET state_enc = ?1 WHERE gid = 'a'",
                params![earlier],
            )
            .unwrap();
        assert!(store.load_group("a").is_err());
        drop(store);
        // Opening it again does not take it up.
        let store = CordnStore::open(dir.path()).unwrap();
        assert!(store.load_group("a").is_err());
    }

    #[test]
    fn values_of_an_earlier_database_are_bound_in_place_once() {
        let dir = tempfile::tempdir().unwrap();
        let keys = NostrKeys::generate();
        let store = CordnStore::open(dir.path()).unwrap();
        store.set_account(&keys, 1).unwrap();
        store.save_group(&group("a", b"state of a")).unwrap();
        store
            .insert_messages(&[message("a", "e1", "one"), message("a", "e2", "two")])
            .unwrap();
        // Written the earlier way, and one value that opens neither way.
        let master_key = *store.master_key;
        for (table, column, row, plain) in [
            (
                "accounts",
                "secret_enc",
                "id = 'primary'",
                keys.secret_bytes().to_vec(),
            ),
            ("groups", "state_enc", "gid = 'a'", b"state of a".to_vec()),
            (
                "messages",
                "content_enc",
                "event_id = 'e1'",
                b"one".to_vec(),
            ),
        ] {
            store
                .conn
                .execute(
                    &format!("UPDATE {table} SET {column} = ?1 WHERE {row}"),
                    params![seal_the_earlier_way(&master_key, &plain)],
                )
                .unwrap();
        }
        let damaged = vec![0xEE; 40];
        store
            .conn
            .execute(
                "UPDATE messages SET content_enc = ?1 WHERE event_id = 'e2'",
                params![damaged],
            )
            .unwrap();
        store.conn.execute_batch("PRAGMA user_version = 0").unwrap();
        drop(store);
        // The checks made before the store opens read the earlier form.
        assert!(can_restore(dir.path()));
        assert!(locked_reason(dir.path()).is_none());

        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(
            store.load_account().unwrap().unwrap().public_key_hex(),
            keys.public_key_hex()
        );
        assert_eq!(
            &**store.load_group("a").unwrap().unwrap().state_bytes,
            b"state of a"
        );
        let bound = value_of(&store, "messages", "content_enc", "event_id = 'e1'");
        assert_eq!(bound[0], BOUND);
        assert_eq!(
            value_of(&store, "messages", "content_enc", "event_id = 'e2'"),
            damaged,
            "a value that opens neither way is left as it was"
        );
        assert!(store.messages("a").is_err());
        drop(store);

        // A second start seals nothing again.
        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(
            value_of(&store, "messages", "content_enc", "event_id = 'e1'"),
            bound
        );
    }
}
