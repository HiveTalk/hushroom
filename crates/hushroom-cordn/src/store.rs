//! Encrypted SQLite local store, kept in the account's folder.

use crate::chat::folders::FolderDoc;
use crate::chat::kinds::{self, KIND_SYSTEM};
use crate::chat::read_marks::{self, ReadMarkRow, ReadMarksDoc};
use crate::chat::{mentions, references};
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
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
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

/// What this device has taken in of the documents its other devices
/// published (Cordn multi-device 8).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredMdState {
    /// For each group, the address of the last document taken in from the
    /// tip. A document whose fetch failed is not here, so it is tried again.
    pub groups: BTreeMap<String, String>,
    /// The address of the last meta document taken in.
    pub meta: Option<String>,
    /// Groups the account stopped following, with the epoch they were at:
    /// a document at that epoch or below does not bring one back.
    pub removed: BTreeMap<String, u64>,
    /// The epoch of the state each address in `groups` holds.
    pub epochs: BTreeMap<String, u64>,
    /// The meta document last taken in or published, kept whole so that a
    /// republish carries forward what this device does not change, such as
    /// another app's last-resort key package (Cordn multi-device 4.2).
    pub last_meta: Option<crate::md::MetaDocument>,
    /// The tips this device has read, newest first: what the dev-mode
    /// panel's transition history shows. Bounded by [`MD_TIP_HISTORY_KEPT`].
    #[serde(default)]
    pub tip_history: Vec<StoredTipObs>,
}

/// The most tip reads the dev-mode history keeps.
pub const MD_TIP_HISTORY_KEPT: usize = 20;

/// One read of the tip, as the dev-mode history shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredTipObs {
    /// When this device read it, Unix milliseconds.
    pub seen_ms: i64,
    /// The outer tip event's id; empty when the relays that answered held
    /// none, or none answered.
    pub event_id: String,
    /// The outer event's `created_at`, in seconds.
    pub tip_created_at: Option<i64>,
    /// Group documents it listed.
    pub groups: usize,
    /// Whether it named a meta document.
    pub meta: bool,
    /// Whether it opened with this account. A tip that does not is not
    /// this account's to follow.
    pub opened: bool,
    /// How many of the asked relays answered at all.
    pub answered: usize,
}

/// A document this device put on a server for the account's other devices,
/// remembered until it is deleted there (Cordn multi-device 12).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredUpload {
    pub address: String,
    pub server: String,
    /// The group of a group document; empty for a meta document.
    pub gid: String,
    pub epoch: u64,
    /// The public key that signed the upload, the only one that can delete
    /// it.
    pub uploader: String,
    pub uploaded_ms: i64,
    /// A tip naming it, or a document whose chain reaches it, was sent to
    /// the relays. It may be on them even if none said so in time, so only
    /// a document never sent with a tip is a leftover.
    pub sent: bool,
    /// When this device first saw the tip list another meta document.
    pub gone_ms: Option<i64>,
    /// Deletes that failed.
    pub tries: u32,
}

/// Commit points of this device's own commits not yet published: the state
/// just after a commit landed, at its cursor (Cordn multi-device 8.5, 10).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredMdOutbox {
    pub commit_points: BTreeMap<String, Vec<StoredCommitPoint>>,
}

/// A group whose stream this device has stopped reading at a message it
/// could not open, while another device of the account may hold the state
/// that opens it (Cordn multi-device 10.6). Kept for each group on its own,
/// under its group's lock.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredHold {
    /// The first message not opened, left unread: the stream is read from
    /// there again.
    #[serde(default)]
    pub cursor: Option<i64>,
    /// When reading stopped there, in milliseconds.
    #[serde(default)]
    pub since_ms: i64,
    /// Where a commit from this account's own place in the group was passed
    /// over: another device moved the group on, and its document is awaited.
    #[serde(default)]
    pub sibling_commit: Option<i64>,
    /// When that commit was passed over, in milliseconds.
    #[serde(default)]
    pub sibling_since_ms: i64,
    /// The epoch at which a held message was given up once the tip had
    /// nothing newer: what else this state cannot open at that epoch is
    /// passed over at once. A document that comes later reads it again.
    #[serde(default)]
    pub given_up_epoch: Option<u64>,
    /// The epoch this device was at when it stopped. A later one ends the hold.
    #[serde(default)]
    pub epoch: u64,
    /// When a read of the tip last found nothing newer for the group.
    #[serde(default)]
    pub confirmed_ms: Option<i64>,
}

/// What this device knows of which state of a group is the one the group
/// follows, when two devices of the account committed from one epoch
/// (Cordn multi-device 10). Kept for each group on its own, under its
/// group's lock.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredFork {
    /// The epoch fingerprints of the states this device has held, by epoch,
    /// the latest [`FORK_FINGERPRINTS_KEPT`]: what a document's `prev`
    /// chain is compared with, to tell a step forward on this device's
    /// branch from a branch that left it.
    pub fingerprints: BTreeMap<u64, String>,
    /// The document this device's state was taken from or published as.
    pub applied: Option<StoredAppliedDocument>,
    /// A commit of this device's that the coordinator took with no commit
    /// from another device of the account before it: the epoch it made and
    /// where it landed. The group follows that state (10, step 1).
    pub won: Option<StoredWonCommit>,
    /// The branch chosen at a fork, so that the documents alone do not
    /// choose again otherwise.
    pub decision: Option<StoredForkDecision>,
    /// Runs of messages another device of the account sent with key
    /// numbers this one had used, at one epoch (10.1). One run heals by
    /// itself, as each device reads past the other's; a second shows it
    /// goes on. Counts only at that epoch: a new epoch gives the account's
    /// place in the group fresh keys.
    pub divergence: Option<StoredDivergence>,
    /// When this device last committed to mend that, Unix milliseconds.
    pub repaired_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDivergence {
    pub epoch: u64,
    pub count: u32,
    /// Where the last run counted began, so a stream read again does not
    /// count it twice.
    #[serde(default)]
    pub cursor: i64,
}

/// How many epochs' fingerprints [`StoredFork`] keeps.
pub const FORK_FINGERPRINTS_KEPT: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAppliedDocument {
    pub address: String,
    pub cursor: i64,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredWonCommit {
    pub epoch: u64,
    pub cursor: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredForkDecision {
    pub epoch: u64,
    pub fingerprint: String,
    /// `coordinator-order`, `third-party` or `rank`.
    pub by: String,
}

impl StoredFork {
    /// Notes the fingerprint of a state this device holds now.
    pub fn note(&mut self, epoch: u64, fingerprint: String) {
        self.fingerprints.insert(epoch, fingerprint);
        while self.fingerprints.len() > FORK_FINGERPRINTS_KEPT {
            self.fingerprints.pop_first();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCommitPoint {
    pub epoch: u64,
    pub cursor: i64,
    /// The ts-mls `ClientState`, base64, as a group document carries it.
    pub client_state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredMdConfig {
    pub enabled: bool,
    /// The dev-mode panel in Settings stays open while this is set: the
    /// tip, its read history and the relay/document probes it can run.
    pub dev_mode: bool,
    pub dek_hex: String,
    pub eph_hex: String,
    pub d_tag: String,
    pub relays: Vec<String>,
    pub servers: Vec<String>,
    pub connection_string: Option<String>,
    pub last_synced_at: Option<i64>,
    /// The tip carries no document key: its documents are sealed to the
    /// account's own key, as the reference client writes them (Cordn
    /// multi-device 7). Folders and read marks, which need the key, do not
    /// sync then.
    pub owner_sealed: bool,
    /// The pairing codes this device had before (Cordn multi-device 11),
    /// kept only to delete what it uploaded with their keys once nothing
    /// needs it, their own tips included (12); dropped when nothing it
    /// noted is left.
    pub retired: Vec<StoredRetiredCode>,
}

/// Where a pairing code this device had put its tip, and the throwaway key
/// that writes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredRetiredCode {
    pub eph_hex: String,
    pub d_tag: String,
    pub relays: Vec<String>,
}

impl StoredMdConfig {
    /// Keeps the code this device has among those it had, before it moves
    /// to the one whose key is `next_eph`; one it had before and takes
    /// again is no longer retired.
    pub fn retire_current(&mut self, next_eph: &str) {
        if !self.eph_hex.is_empty()
            && self.eph_hex != next_eph
            && !self.retired.iter().any(|r| r.eph_hex == self.eph_hex)
        {
            self.retired.push(StoredRetiredCode {
                eph_hex: self.eph_hex.clone(),
                d_tag: self.d_tag.clone(),
                relays: self.relays.clone(),
            });
        }
        self.retired.retain(|r| r.eph_hex != next_eph);
    }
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

/// A group this device holds, without its MLS state bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInfo {
    pub gid: String,
    pub coordinator_pubkey: String,
    pub epoch: u64,
    pub last_cursor: i64,
    pub fetch_cursor: i64,
    pub join_epoch: u64,
    pub status: String,
    pub metadata: Option<GroupMetadata>,
    pub created_at: i64,
    pub unread_count: u32,
    pub mention_count: u32,
    pub last_read_cursor: i64,
    pub member_count: usize,
    pub other_member: Option<String>,
    pub behind_cursor: Option<i64>,
    pub branch: Option<String>,
}

/// A message's tags and media key: [`CordnStore::message_tags`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageTags {
    pub tags: Vec<Vec<String>>,
    pub media_key: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindMessage {
    pub created_at: i64,
    pub tags: Vec<Vec<String>>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Message,
    Mention,
    Reaction,
}

impl MessageRecord {
    /// Shared by unread counts, read receipts and desktop notifications.
    pub fn activity(&self, own_pk: &str) -> Option<Activity> {
        if self.sender.eq_ignore_ascii_case(own_pk)
            || matches!(self.direction.as_str(), "out" | "outbound")
        {
            return None;
        }
        if self.kind == kinds::KIND_REACTION {
            // A reaction's p tag names the author, not an @mention.
            let reaction = references::parse_reaction(self.kind, &self.content, &self.tags)?;
            return reaction
                .target_pubkey
                .eq_ignore_ascii_case(own_pk)
                .then_some(Activity::Reaction);
        }
        if !kinds::is_primary(self.kind) || self.kind == KIND_SYSTEM {
            return None;
        }
        let mentioned = references::parse_mentions(&self.tags, &self.content)
            .iter()
            .chain(mentions::pubkeys_in(&self.content).iter())
            .any(|pk| pk.eq_ignore_ascii_case(own_pk));
        Some(if mentioned {
            Activity::Mention
        } else {
            Activity::Message
        })
    }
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

/// What removing a coordinator takes from this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoordinatorPurge {
    pub groups: usize,
    pub key_packages: usize,
    pub invitations: usize,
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
    /// Another device of this account committed from the same epoch first:
    /// the group follows that one, which comes in that device's document.
    pub const LOST_TO_SIBLING: &str = "lost-sibling";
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
fn saved_account(dir: &Path) -> Option<Vec<u8>> {
    let db_path = crate::device_key::database_path(dir);
    if !db_path.is_file() {
        return None;
    }
    let conn = Connection::open(&db_path).ok()?;
    conn.query_row("SELECT secret_enc FROM accounts LIMIT 1", [], |r| r.get(0))
        .ok()
}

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
        Some(sealed) if open_with_key(master_key, &sealed).is_err() => {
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

/// The account saved in `dir` that a resume would open: its public key and
/// what its own profile last said on this device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedIdentity {
    /// Lowercase hex.
    pub pubkey: String,
    /// Empty when this device keeps no profile for the account. Only the
    /// name, display name and picture address are read.
    pub details: ProfileDetails,
}

/// The account in `dir` when it can be resumed: `master.key` opens its
/// saved secret, as [`can_restore`] asks. The public key and the account's
/// own profile are plain columns, read on the same connection; nothing
/// sealed is opened beyond that check, and nothing is written, though
/// opening the database may leave SQLite's empty `-wal` and `-shm` files
/// beside it. The store keeps one account at a time, so this is the one a
/// resume opens.
pub fn restorable_identity(dir: &Path) -> Option<SavedIdentity> {
    if !dir.join("master.key").is_file() {
        return None;
    }
    let master_key = crate::device_key::read_master_key(dir).ok()?;
    let db_path = crate::device_key::database_path(dir);
    if !db_path.is_file() {
        return None;
    }
    let conn = Connection::open(&db_path).ok()?;
    let (sealed, pubkey): (Vec<u8>, String) = conn
        .query_row("SELECT secret_enc, pubkey FROM accounts LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok()?;
    let plain = open_with_key(&master_key, &sealed)
        .map(Zeroizing::new)
        .ok()?;
    if <[u8; 32]>::try_from(plain.as_slice()).is_err()
        && serde_json::from_slice::<StoredAccountAuth>(&plain).is_err()
    {
        return None;
    }
    let pubkey = pubkey.to_ascii_lowercase();
    let details = conn
        .query_row(
            "SELECT name, display_name, picture FROM profiles WHERE pubkey = ?1",
            params![pubkey],
            |r| {
                Ok(ProfileDetails {
                    name: r.get(0)?,
                    display_name: r.get(1)?,
                    picture: r.get(2)?,
                    ..Default::default()
                })
            },
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or_default();
    Some(SavedIdentity { pubkey, details })
}

/// Returns `true` when `<dir>` contains an initialized, restorable account.
pub fn can_restore(dir: &Path) -> bool {
    restorable_identity(dir).is_some()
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
             PRAGMA cache_size = -500;
             PRAGMA mmap_size = 0;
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

        // Which coordinators each last-resort key package is published on:
        // one package serves the account on all of them (Cordn multi-device
        // 11.5). Made once from what each package's row names.
        let claims_new: bool = conn.query_row(
            "SELECT COUNT(*) = 0 FROM sqlite_master WHERE type = 'table' AND name = 'key_package_claims'",
            [],
            |r| r.get(0),
        )?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS key_package_claims (
                 kp_ref TEXT NOT NULL,
                 coordinator_pubkey TEXT NOT NULL,
                 PRIMARY KEY (kp_ref, coordinator_pubkey)
             );",
        )?;
        if claims_new {
            conn.execute(
                "INSERT OR IGNORE INTO key_package_claims (kp_ref, coordinator_pubkey)
                 SELECT kp_ref, coordinator_pubkey FROM key_packages
                 WHERE is_last_resort = 1 AND consumed = 0",
                [],
            )?;
        }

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

        Ok(Self {
            root,
            master_key,
            conn,
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        seal_with_key(&self.master_key, plain)
    }

    fn open_blob(&self, sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
        open_with_key(&self.master_key, sealed)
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
        let enc = self.seal(&sec)?;
        sec.zeroize();
        let pk = keys.public_key_hex();
        self.conn.execute("DELETE FROM accounts", [])?;
        self.conn.execute(
            "INSERT INTO accounts (id, pubkey, secret_enc, created_at) VALUES (?1, ?2, ?3, ?4)",
            params!["primary", pk, enc, created_at],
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
        let enc = self.seal(&payload)?;
        payload.zeroize();
        self.conn.execute("DELETE FROM accounts", [])?;
        self.conn.execute(
            "INSERT INTO accounts (id, pubkey, secret_enc, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![
                "primary",
                cfg.user_pubkey.to_ascii_lowercase(),
                enc,
                created_at
            ],
        )?;
        Ok(())
    }

    pub fn load_account_auth(&self) -> Result<Option<StoredAccountAuth>, StoreError> {
        let row: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT secret_enc FROM accounts LIMIT 1", [], |r| r.get(0))
            .optional()?;
        match row {
            Some(enc) => {
                let mut plain = self.open_blob(&enc)?;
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

    pub fn set_coordinator_label(&self, pubkey: &str, label: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE coordinators SET label = ?1 WHERE pubkey = ?2",
            params![label.trim(), pubkey.to_ascii_lowercase()],
        )?;
        if changed == 0 {
            return Err(StoreError::Invalid("Coordinator not found".into()));
        }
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

    /// What removing a coordinator takes from this device: its groups,
    /// the key packages kept for it and the invitations that came through
    /// it.
    pub fn coordinator_purge_impact(&self, pubkey: &str) -> Result<CoordinatorPurge, StoreError> {
        let pk = pubkey.to_ascii_lowercase();
        let count = |sql: &str| -> Result<usize, StoreError> {
            let n: i64 = self.conn.query_row(sql, params![pk], |r| r.get(0))?;
            Ok(usize::try_from(n).unwrap_or(0))
        };
        Ok(CoordinatorPurge {
            groups: count("SELECT COUNT(*) FROM groups WHERE coordinator_pubkey = ?1")?,
            key_packages: count(
                "SELECT COUNT(*) FROM key_packages WHERE coordinator_pubkey = ?1
                 AND (is_last_resort = 0 OR kp_ref NOT IN
                      (SELECT kp_ref FROM key_package_claims WHERE coordinator_pubkey != ?1))",
            )?,
            invitations: count("SELECT COUNT(*) FROM welcomes WHERE coordinator_pubkey = ?1")?,
        })
    }

    /// Removes a coordinator and everything this device keeps for it, in
    /// one transaction: its groups with their MLS state, messages, unsent
    /// echoes and commits, the key packages kept for it, the invitations,
    /// join requests and acknowledgements that came through it. Nothing is
    /// sent: taking the key packages back from the coordinator is the
    /// runtime's. When it was the default, the oldest coordinator left
    /// becomes the default.
    pub fn purge_coordinator(&self, pubkey: &str) -> Result<CoordinatorPurge, StoreError> {
        let pk = pubkey.to_ascii_lowercase();
        let impact = self.coordinator_purge_impact(&pk)?;
        let writes = self.conn.unchecked_transaction()?;
        for table in ["messages", "outbound_echoes", "pending_commits"] {
            writes.execute(
                &format!(
                    "DELETE FROM {table} WHERE gid IN
                     (SELECT gid FROM groups WHERE coordinator_pubkey = ?1)"
                ),
                params![pk],
            )?;
        }
        // A last-resort package published on other coordinators too is
        // theirs still: only this coordinator's claim on it goes.
        writes.execute(
            "DELETE FROM key_package_claims WHERE coordinator_pubkey = ?1",
            params![pk],
        )?;
        writes.execute(
            "DELETE FROM key_packages WHERE coordinator_pubkey = ?1
             AND (is_last_resort = 0 OR kp_ref NOT IN (SELECT kp_ref FROM key_package_claims))",
            params![pk],
        )?;
        for table in ["acks", "join_requests", "welcomes", "groups"] {
            writes.execute(
                &format!("DELETE FROM {table} WHERE coordinator_pubkey = ?1"),
                params![pk],
            )?;
        }
        let was_default: bool = writes
            .query_row(
                "SELECT is_default FROM coordinators WHERE pubkey = ?1",
                params![pk],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some_and(|d| d != 0);
        writes.execute("DELETE FROM coordinators WHERE pubkey = ?1", params![pk])?;
        if was_default {
            writes.execute(
                "UPDATE coordinators SET is_default = 1 WHERE pubkey =
                 (SELECT pubkey FROM coordinators ORDER BY created_at ASC, pubkey LIMIT 1)",
                [],
            )?;
        }
        writes.commit()?;
        Ok(impact)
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
        let state_enc = self.seal(&g.state_bytes)?;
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
                let state_bytes = self.open_blob(&state_enc)?.into();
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

    pub fn group_info(&self, gid: &str) -> Result<Option<GroupInfo>, StoreError> {
        self.conn
            .query_row(
                "SELECT gid, coordinator_pubkey, epoch, last_cursor, fetch_cursor, join_epoch,
                        status, metadata_json, created_at, unread_count, mention_count,
                        last_read_cursor, member_count, other_member, behind_cursor, branch
                 FROM groups WHERE gid = ?1",
                params![gid],
                row_to_group_info,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn group_infos(&self) -> Result<Vec<GroupInfo>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT gid, coordinator_pubkey, epoch, last_cursor, fetch_cursor, join_epoch,
                    status, metadata_json, created_at, unread_count, mention_count,
                    last_read_cursor, member_count, other_member, behind_cursor, branch
             FROM groups ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_group_info)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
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
    pub fn raise_read_marks(
        &self,
        doc: &ReadMarksDoc,
        own_pk: &str,
    ) -> Result<Vec<String>, StoreError> {
        if doc.marks.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT gid, last_read_cursor FROM groups")?;
        let existing: Vec<(String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut changed = Vec::new();
        for (gid, cur_read) in existing {
            let Some(mark) = doc.marks.get(&read_marks::key(&gid)) else {
                continue;
            };
            if mark.cursor <= cur_read {
                continue;
            }
            if self.advance_read_mark(&gid, mark.cursor, own_pk)? {
                changed.push(gid);
            }
        }
        Ok(changed)
    }

    /// Only count rows crossed by this scroll, not the entire remaining history.
    pub(crate) fn advance_read_mark(
        &self,
        gid: &str,
        cursor: i64,
        own_pk: &str,
    ) -> Result<bool, StoreError> {
        let Some(group) = self.group_info(gid)? else {
            return Ok(false);
        };
        if cursor <= group.last_read_cursor {
            return Ok(false);
        }
        let (mut unread, mut mentions) = (group.unread_count, group.mention_count);
        if cursor >= group.last_cursor {
            (unread, mentions) = (0, 0);
        } else if unread > 0 {
            for row in self.select_messages(
                "WHERE gid = ?1 AND cursor > ?2 AND cursor <= ?3",
                params![gid, group.last_read_cursor, cursor],
            )? {
                if let Some(activity) = row.activity(own_pk) {
                    unread = unread.saturating_sub(1);
                    if activity == Activity::Mention {
                        mentions = mentions.saturating_sub(1);
                    }
                }
            }
        }
        self.conn.execute(
            "UPDATE groups SET last_read_cursor = ?1, unread_count = ?2, mention_count = ?3
             WHERE gid = ?4",
            params![cursor, unread, mentions.min(unread), gid],
        )?;
        Ok(true)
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
            let content_enc = self.seal(m.content.as_bytes())?;
            let tags_json = serde_json::to_vec(&m.tags).unwrap_or_else(|_| b"[]".to_vec());
            let tags_enc = self.seal(&tags_json)?;
            let media_key_enc = match &m.media_key {
                Some(mk) => Some(self.seal(mk)?),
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

    /// The same, only for the rows after `after_cursor`.
    pub fn delete_messages_with_event_prefix_after(
        &self,
        gid: &str,
        prefix: &str,
        after_cursor: i64,
    ) -> Result<usize, StoreError> {
        let deleted = self.conn.execute(
            "DELETE FROM messages WHERE gid = ?1 AND substr(event_id, 1, ?3) = ?2 AND cursor > ?4",
            params![gid, prefix, prefix.len() as i64, after_cursor],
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
        self.select_messages(
            "WHERE gid = ?1 ORDER BY cursor ASC, created_at ASC, rowid ASC",
            params![gid],
        )
    }

    /// A group's newest `limit` messages, oldest first: what a conversation
    /// opens with, without opening its whole history.
    pub fn latest_messages(
        &self,
        gid: &str,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StoreError> {
        let mut out = self.select_messages(
            "WHERE gid = ?1 ORDER BY cursor DESC, created_at DESC, rowid DESC LIMIT ?2",
            params![gid, i64::try_from(limit).unwrap_or(i64::MAX)],
        )?;
        out.reverse();
        Ok(out)
    }

    pub(crate) fn message_page(
        &self,
        gid: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StoreError> {
        self.select_messages(
            "WHERE gid = ?1 ORDER BY cursor, created_at, rowid LIMIT ?2 OFFSET ?3",
            params![
                gid,
                i64::try_from(limit).unwrap_or(i64::MAX),
                i64::try_from(offset).unwrap_or(i64::MAX)
            ],
        )
    }

    /// A group's newest message of one of `kinds`, if it has one: what a
    /// list of chats shows under the group's name.
    pub fn latest_of_kinds(
        &self,
        gid: &str,
        kinds: &[i32],
    ) -> Result<Option<MessageRecord>, StoreError> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let list = kinds
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut out = self.select_messages(
            &format!(
                "WHERE gid = ?1 AND kind IN ({list}) \
                 ORDER BY cursor DESC, created_at DESC, rowid DESC LIMIT 1"
            ),
            params![gid],
        )?;
        Ok(out.pop())
    }

    /// One message of a group, by its event id.
    pub fn message(&self, gid: &str, event_id: &str) -> Result<Option<MessageRecord>, StoreError> {
        Ok(self
            .select_messages("WHERE gid = ?1 AND event_id = ?2", params![gid, event_id])?
            .pop())
    }

    /// The messages of a group with these event ids, in no set order.
    pub fn messages_by_id(
        &self,
        gid: &str,
        event_ids: &[&str],
    ) -> Result<Vec<MessageRecord>, StoreError> {
        let mut out = Vec::with_capacity(event_ids.len());
        for event_id in event_ids {
            out.extend(self.message(gid, event_id)?);
        }
        Ok(out)
    }

    /// A message and every one after it in its group, oldest first: all
    /// that can react to it, vote in it or change it.
    pub fn messages_from(
        &self,
        gid: &str,
        event_id: &str,
    ) -> Result<Vec<MessageRecord>, StoreError> {
        self.select_messages(
            "WHERE gid = ?1 AND (cursor, created_at, rowid) >= (
                 SELECT cursor, created_at, rowid FROM messages
                 WHERE gid = ?1 AND event_id = ?2)
             ORDER BY cursor ASC, created_at ASC, rowid ASC",
            params![gid, event_id],
        )
    }

    /// How many of a group's messages are `event_id` or newer: how long a
    /// window of its newest has to be to hold it. None when it isn't kept.
    pub fn messages_since_count(
        &self,
        gid: &str,
        event_id: &str,
    ) -> Result<Option<usize>, StoreError> {
        let count: Option<i64> = self.conn.query_row(
            "SELECT CASE WHEN EXISTS (
                     SELECT 1 FROM messages WHERE gid = ?1 AND event_id = ?2)
                 THEN (SELECT COUNT(*) FROM messages
                       WHERE gid = ?1 AND (cursor, created_at, rowid) >= (
                           SELECT cursor, created_at, rowid FROM messages
                           WHERE gid = ?1 AND event_id = ?2))
                 END",
            params![gid, event_id],
            |r| r.get(0),
        )?;
        Ok(count.map(|n| usize::try_from(n).unwrap_or(0)))
    }

    /// Every message's tags and media key in a group, oldest first, without
    /// opening what the messages say: what a scan for the files and emoji
    /// they carry needs.
    pub fn message_tags(&self, gid: &str) -> Result<Vec<MessageTags>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT tags_enc, media_key_enc FROM messages WHERE gid = ?1
             ORDER BY cursor ASC, created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![gid], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (tags_enc, media_key_enc) = row?;
            let tags_bytes = self.open_blob(&tags_enc)?;
            let tags: Vec<Vec<String>> = serde_json::from_slice(&tags_bytes).unwrap_or_default();
            let media_key = match media_key_enc {
                Some(enc) => Some(self.open_blob(&enc)?),
                None => None,
            };
            out.push(MessageTags { tags, media_key });
        }
        Ok(out)
    }

    /// How many of a group's messages came after `cursor`.
    pub fn messages_after_cursor_count(&self, gid: &str, cursor: i64) -> Result<usize, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE gid = ?1 AND cursor > ?2",
            params![gid, cursor],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// How many messages a group keeps.
    pub fn message_count(&self, gid: &str) -> Result<usize, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE gid = ?1",
            params![gid],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Messages chosen and ordered by `filter`, a `WHERE` clause and what
    /// follows it, opened.
    fn select_messages(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<MessageRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT gid, cursor, event_id, sender, kind, created_at, at_ms, direction,
                    content_enc, tags_enc, media_key_enc
             FROM messages {filter}"
        ))?;
        let rows = stmt.query_map(params, |r| {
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
            let content = String::from_utf8(self.open_blob(&content_enc)?)
                .map_err(|e| StoreError::Crypto(e.to_string()))?;
            let tags_bytes = self.open_blob(&tags_enc)?;
            let tags: Vec<Vec<String>> = serde_json::from_slice(&tags_bytes).unwrap_or_default();
            let media_key = match media_key_enc {
                Some(enc) => Some(self.open_blob(&enc)?),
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

    pub fn message_prefix_counts(
        &self,
        prefix: &str,
    ) -> Result<HashMap<String, usize>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT gid, COUNT(*) FROM messages
             WHERE substr(event_id, 1, ?2) = ?1
             GROUP BY gid",
        )?;
        let rows = stmt.query_map(params![prefix, prefix.len() as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (gid, count) = row?;
            if count > 0 {
                out.insert(gid, count as usize);
            }
        }
        Ok(out)
    }

    pub fn messages_of_kind(
        &self,
        kind: i32,
    ) -> Result<HashMap<String, Vec<KindMessage>>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT gid, created_at, tags_enc
             FROM messages WHERE kind = ?1
             ORDER BY cursor ASC, created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![kind], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        let mut out: HashMap<String, Vec<KindMessage>> = HashMap::new();
        for row in rows {
            let (gid, created_at, tags_enc) = row?;
            let tags_bytes = self.open_blob(&tags_enc)?;
            let tags: Vec<Vec<String>> = serde_json::from_slice(&tags_bytes).unwrap_or_default();
            out.entry(gid)
                .or_default()
                .push(KindMessage { created_at, tags });
        }
        Ok(out)
    }

    pub fn record_outbound_echo(&self, echo: &OutboundEchoRecord) -> Result<(), StoreError> {
        let content_enc = self.seal(echo.content.as_bytes())?;
        let tags_json = serde_json::to_vec(&echo.tags).unwrap_or_else(|_| b"[]".to_vec());
        let tags_enc = self.seal(&tags_json)?;
        let media_key_enc = match &echo.media_key {
            Some(mk) => Some(self.seal(mk)?),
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
        self.conn.execute(
            "INSERT OR REPLACE INTO pending_commits
             (gid, sealed_b64, pre_epoch, pre_state_enc, post_state_enc, status,
              landed_cursor, landed_at, followup_enc, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                commit.gid,
                commit.sealed_b64,
                commit.pre_epoch as i64,
                self.seal(&commit.pre_state)?,
                self.seal(&commit.post_state)?,
                commit.status,
                commit.landed_cursor,
                commit.landed_at,
                self.seal(&commit.followup)?,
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
            commits.push(PendingCommitRecord {
                gid,
                sealed_b64,
                pre_epoch: pre_epoch as u64,
                pre_state: self.open_blob(&pre)?,
                post_state: self.open_blob(&post)?,
                status,
                landed_cursor,
                landed_at,
                followup: self.open_blob(&followup)?,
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
        let content = String::from_utf8(self.open_blob(&c_enc)?)
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        let tags: Vec<Vec<String>> =
            serde_json::from_slice(&self.open_blob(&t_enc)?).unwrap_or_default();
        let media_key = match mk_enc {
            Some(enc) => Some(self.open_blob(&enc)?),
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
        let priv_enc = self.seal(&kp.priv_bytes)?;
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
                let priv_bytes = self.open_blob(&priv_enc)?;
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
                "SELECT k.kp_ref FROM key_packages k
                 JOIN key_package_claims c ON c.kp_ref = k.kp_ref
                 WHERE c.coordinator_pubkey = ?1 AND k.is_last_resort = 1 AND k.consumed = 0
                 ORDER BY k.created_at DESC LIMIT 1",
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
        self.conn.execute(
            "DELETE FROM key_package_claims WHERE kp_ref = ?1",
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

    /// The coordinators a last-resort key package is published on, as this
    /// device knows it.
    pub fn key_package_claims(&self, kp_ref: &str) -> Result<Vec<String>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT coordinator_pubkey FROM key_package_claims WHERE kp_ref = ?1
             ORDER BY coordinator_pubkey",
        )?;
        let rows = stmt.query_map(params![kp_ref], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Notes that a coordinator serves this last-resort key package, in
    /// place of any other of the account's: it keeps one. Returns whether
    /// that changed anything.
    pub fn claim_last_resort(
        &self,
        kp_ref: &str,
        coordinator_pubkey: &str,
    ) -> Result<bool, StoreError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let others = self.conn.execute(
            "DELETE FROM key_package_claims WHERE coordinator_pubkey = ?1 AND kp_ref != ?2",
            params![pk, kp_ref],
        )?;
        let added = self.conn.execute(
            "INSERT OR IGNORE INTO key_package_claims (kp_ref, coordinator_pubkey) VALUES (?1, ?2)",
            params![kp_ref, pk],
        )?;
        Ok(others + added > 0)
    }

    /// Notes that a coordinator no longer serves this key package.
    /// Returns whether there was such a claim.
    pub fn drop_key_package_claim(
        &self,
        kp_ref: &str,
        coordinator_pubkey: &str,
    ) -> Result<bool, StoreError> {
        let n = self.conn.execute(
            "DELETE FROM key_package_claims WHERE kp_ref = ?1 AND coordinator_pubkey = ?2",
            params![kp_ref, coordinator_pubkey.to_ascii_lowercase()],
        )?;
        Ok(n > 0)
    }

    /// Takes another device's word for where a last-resort key package is
    /// published (11.5): exactly those coordinators, each in place of any
    /// other package of the account's. Returns whether that changed
    /// anything.
    pub fn set_last_resort_claims(
        &self,
        kp_ref: &str,
        coordinators: &[String],
    ) -> Result<bool, StoreError> {
        let before = self.key_package_claims(kp_ref)?;
        let mut changed = false;
        for pk in &before {
            if !coordinators.iter().any(|c| c.eq_ignore_ascii_case(pk)) {
                self.drop_key_package_claim(kp_ref, pk)?;
                changed = true;
            }
        }
        for pk in coordinators {
            changed |= self.claim_last_resort(kp_ref, pk)?;
        }
        Ok(changed)
    }

    /// The account's last-resort key package, the one every coordinator
    /// should serve and the meta document carries (11.5): `preferred` when
    /// it is held and published somewhere, else the newest one published
    /// somewhere. One published nowhere never displaces one that is.
    pub fn account_last_resort(
        &self,
        preferred: Option<&str>,
    ) -> Result<Option<KeyPackageRecord>, StoreError> {
        let claimed = |kp_ref: &str| -> Result<bool, StoreError> {
            Ok(!self.key_package_claims(kp_ref)?.is_empty())
        };
        if let Some(kp_ref) = preferred
            && claimed(kp_ref)?
            && let Some(rec) = self.load_key_package(kp_ref)?
            && rec.is_last_resort
            && !rec.consumed
        {
            return Ok(Some(rec));
        }
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT k.kp_ref FROM key_packages k
                 WHERE k.is_last_resort = 1 AND k.consumed = 0
                   AND k.kp_ref IN (SELECT kp_ref FROM key_package_claims)
                 ORDER BY k.created_at DESC, k.kp_ref LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            Some(kp_ref) => self.load_key_package(&kp_ref),
            None => Ok(None),
        }
    }

    /// Whether this device changed where its last-resort key package is
    /// published since its meta document last went out: another device's
    /// older word is not taken over it until it has (11.5).
    fn kv_u64(&self, key: &str) -> Result<u64, StoreError> {
        Ok(self
            .get_kv(key)?
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.parse().ok())
            .unwrap_or(0))
    }

    /// How many times this device changed where its last-resort package is
    /// published (Cordn multi-device 11.5).
    pub fn md_claims_changes(&self) -> Result<u64, StoreError> {
        self.kv_u64("md.kp_claims_changes")
    }

    /// Notes one more such change, not sent to the other devices yet.
    pub fn note_md_claims_changed(&self) -> Result<(), StoreError> {
        let n = self.md_claims_changes()? + 1;
        self.set_kv("md.kp_claims_changes", n.to_string().as_bytes())
    }

    /// Notes that the tip carries this device's word on its claims as of
    /// `changes`, the count when that word was taken.
    pub fn note_md_claims_sent(&self, changes: u64) -> Result<(), StoreError> {
        let sent = self.kv_u64("md.kp_claims_sent")?;
        if changes > sent {
            self.set_kv("md.kp_claims_sent", changes.to_string().as_bytes())?;
        }
        Ok(())
    }

    /// Whether a change of this device's claims has not reached the tip.
    pub fn md_claims_unsent(&self) -> Result<bool, StoreError> {
        Ok(self.md_claims_changes()? > self.kv_u64("md.kp_claims_sent")?)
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

    /// Everyone this account has a conversation with: the other person of
    /// each DM and whoever has written in any group, as lowercase hex.
    /// The account itself is among them when it has written anything.
    pub fn conversation_people(&self) -> Result<HashSet<String>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT lower(sender) FROM messages
             UNION SELECT lower(other_member) FROM groups WHERE other_member IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut people = HashSet::new();
        for row in rows {
            people.insert(row?);
        }
        Ok(people)
    }

    pub fn load_petnames(&self) -> Result<HashMap<String, String>, StoreError> {
        match self.get_kv("local_petnames")? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            None => Ok(HashMap::new()),
        }
    }

    pub fn save_petnames(&self, petnames: &HashMap<String, String>) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(petnames).unwrap_or_default();
        self.set_kv("local_petnames", &bytes)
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

    /// When this device first found that another device of the account
    /// moved a group on and sync never brought its state, if it has not
    /// been dealt with since.
    pub fn md_sync_stopped(&self) -> Result<Option<i64>, StoreError> {
        Ok(self
            .get_kv("md.sync_stopped_ms")?
            .and_then(|b| <[u8; 8]>::try_from(b.as_slice()).ok())
            .map(i64::from_le_bytes))
    }

    /// Sets or forgets when sync was found stopped; forgetting it forgets
    /// too that it was shown, so a stop found after is shown again.
    pub fn set_md_sync_stopped(&self, at_ms: Option<i64>) -> Result<(), StoreError> {
        match at_ms {
            Some(at) => self.set_kv("md.sync_stopped_ms", &at.to_le_bytes()),
            None => {
                self.conn.execute(
                    "DELETE FROM kv WHERE key IN ('md.sync_stopped_ms', 'md.sync_stopped_shown')",
                    [],
                )?;
                Ok(())
            }
        }
    }

    /// Whether the stop [`Self::md_sync_stopped`] holds was shown over the
    /// chat already.
    pub fn md_sync_stopped_shown(&self) -> Result<bool, StoreError> {
        Ok(self.get_kv("md.sync_stopped_shown")?.is_some())
    }

    pub fn set_md_sync_stopped_shown(&self) -> Result<(), StoreError> {
        self.set_kv("md.sync_stopped_shown", &[1])
    }

    pub fn load_md_state(&self) -> Result<StoredMdState, StoreError> {
        match self.get_kv("md.state")? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            None => Ok(StoredMdState::default()),
        }
    }

    pub fn save_md_state(&self, state: &StoredMdState) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(state).unwrap_or_default();
        self.set_kv("md.state", &bytes)
    }

    pub fn load_md_outbox(&self) -> Result<StoredMdOutbox, StoreError> {
        match self.get_kv("md.outbox")? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            None => Ok(StoredMdOutbox::default()),
        }
    }

    pub fn save_md_outbox(&self, outbox: &StoredMdOutbox) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(outbox).unwrap_or_default();
        self.set_kv("md.outbox", &bytes)
    }

    /// The documents this device uploaded and has not deleted yet.
    pub fn load_md_uploads(&self) -> Result<Vec<StoredUpload>, StoreError> {
        match self.get_kv("md.uploads")? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            None => Ok(Vec::new()),
        }
    }

    pub fn save_md_uploads(&self, uploads: &[StoredUpload]) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(uploads).unwrap_or_default();
        self.set_kv("md.uploads", &bytes)
    }

    pub fn load_md_hold(&self, gid: &str) -> Result<Option<StoredHold>, StoreError> {
        Ok(self
            .get_kv(&format!("md.hold.{gid}"))?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok()))
    }

    /// Saves the group's hold, or with `None` ends it.
    pub fn save_md_hold(&self, gid: &str, hold: Option<&StoredHold>) -> Result<(), StoreError> {
        let key = format!("md.hold.{gid}");
        match hold {
            Some(hold) => self.set_kv(&key, &serde_json::to_vec(hold).unwrap_or_default()),
            None => {
                self.conn
                    .execute("DELETE FROM kv WHERE key = ?1", params![key])?;
                Ok(())
            }
        }
    }

    pub fn load_md_fork(&self, gid: &str) -> Result<StoredFork, StoreError> {
        Ok(self
            .get_kv(&format!("md.fork.{gid}"))?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default())
    }

    pub fn save_md_fork(&self, gid: &str, fork: &StoredFork) -> Result<(), StoreError> {
        self.set_kv(
            &format!("md.fork.{gid}"),
            &serde_json::to_vec(fork).unwrap_or_default(),
        )
    }

    /// Notes the fingerprint of the state a group holds now, if it is not
    /// noted already.
    /// Counts a run of messages another device of the account sent with
    /// key numbers this one had used, beginning at `cursor` at `epoch`, and
    /// says how many runs there have been at it. A run already counted
    /// counts once.
    pub fn note_md_divergence(
        &self,
        gid: &str,
        epoch: u64,
        cursor: i64,
    ) -> Result<u32, StoreError> {
        let mut fork = self.load_md_fork(gid)?;
        let count = match &fork.divergence {
            Some(d) if d.epoch == epoch && cursor <= d.cursor => return Ok(d.count),
            Some(d) if d.epoch == epoch => d.count.saturating_add(1),
            _ => 1,
        };
        fork.divergence = Some(StoredDivergence {
            epoch,
            count,
            cursor,
        });
        self.save_md_fork(gid, &fork)?;
        Ok(count)
    }

    pub fn note_md_fingerprint(
        &self,
        gid: &str,
        epoch: u64,
        fingerprint: String,
    ) -> Result<(), StoreError> {
        let mut fork = self.load_md_fork(gid)?;
        if fork.fingerprints.get(&epoch) != Some(&fingerprint) {
            fork.note(epoch, fingerprint);
            self.save_md_fork(gid, &fork)?;
        }
        Ok(())
    }

    /// The groups with a hold.
    pub fn md_held_groups(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key FROM kv WHERE key LIKE 'md.hold.%'")?;
        let keys = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(Result::ok)
            .filter_map(|k| k.strip_prefix("md.hold.").map(str::to_string))
            .collect();
        Ok(keys)
    }

    pub fn save_media_cache(&self, key_hex: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        self.media_cache().save(key_hex, bytes)
    }

    pub fn load_media_cache(&self, key_hex: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.media_cache().load(key_hex)
    }

    fn set_kv(&self, key: &str, val: &[u8]) -> Result<(), StoreError> {
        let enc = self.seal(val)?;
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
            Some(b) => self.open_blob(&b).map(Some),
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

fn row_to_group_info(r: &rusqlite::Row<'_>) -> rusqlite::Result<GroupInfo> {
    let meta_json: Option<String> = r.get(7)?;
    Ok(GroupInfo {
        gid: r.get(0)?,
        coordinator_pubkey: r.get(1)?,
        epoch: r.get::<_, i64>(2)?.max(0) as u64,
        last_cursor: r.get(3)?,
        fetch_cursor: r.get(4)?,
        join_epoch: r.get::<_, i64>(5)?.max(0) as u64,
        status: r.get(6)?,
        metadata: meta_json.as_deref().and_then(parse_metadata_json),
        created_at: r.get(8)?,
        unread_count: r.get::<_, i64>(9)?.max(0) as u32,
        mention_count: r.get::<_, i64>(10)?.max(0) as u32,
        last_read_cursor: r.get(11)?,
        member_count: r.get::<_, i64>(12)?.max(0) as usize,
        other_member: r.get(13)?,
        behind_cursor: r.get(14)?,
        branch: r.get(15)?,
    })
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

/// The most the media cache keeps on disk. Past it, the files used longest
/// ago go, down to three quarters of it; they download again when shown.
pub const MEDIA_CACHE_BYTES: u64 = 500 * 1024 * 1024;

impl MediaCache {
    fn dir(&self) -> PathBuf {
        self.root.join("media")
    }

    /// The cached files, with their sizes and when each was last used.
    fn entries(&self) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        let Ok(read) = fs::read_dir(self.dir()) else {
            return Vec::new();
        };
        read.filter_map(Result::ok)
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                meta.is_file().then(|| {
                    let used = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    (entry.path(), meta.len(), used)
                })
            })
            .collect()
    }

    /// How much the cache keeps on disk.
    pub fn size(&self) -> u64 {
        self.entries().iter().map(|(_, len, _)| len).sum()
    }

    /// Removes every cached file; returns how many bytes that freed.
    pub fn clear(&self) -> u64 {
        self.entries()
            .into_iter()
            .filter(|(path, _, _)| fs::remove_file(path).is_ok())
            .map(|(_, len, _)| len)
            .sum()
    }

    /// Keeps the cache under `most` bytes, removing the files used longest
    /// ago down to three quarters of it.
    pub fn trim_to(&self, most: u64) {
        let mut entries = self.entries();
        let mut total: u64 = entries.iter().map(|(_, len, _)| len).sum();
        if total <= most {
            return;
        }
        entries.sort_by_key(|(_, _, used)| *used);
        let keep = most / 4 * 3;
        for (path, len, _) in entries {
            if total <= keep {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }

    fn path_for(&self, key_hex: &str) -> PathBuf {
        let safe = key_hex
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect::<String>();
        self.root.join("media").join(safe)
    }

    pub fn save(&self, key_hex: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        let path = self.path_for(key_hex);
        let sealed = seal_with_key(&self.master_key, bytes)?;
        fs::write(&path, sealed)?;
        self.trim_to(MEDIA_CACHE_BYTES);
        Ok(path)
    }

    /// How large the sealed copy of a file is, when the cache has one.
    pub fn kept_len(&self, key_hex: &str) -> Option<u64> {
        fs::metadata(self.path_for(key_hex))
            .ok()
            .filter(fs::Metadata::is_file)
            .map(|meta| meta.len())
    }

    pub fn load(&self, key_hex: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let path = self.path_for(key_hex);
        if !path.is_file() {
            return Ok(None);
        }
        let sealed = fs::read(&path)?;
        // Marked as used now, so it's among the last to go.
        if let Ok(file) = fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        open_with_key(&self.master_key, &sealed).map(Some)
    }
}

fn seal_with_key(master_key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, StoreError> {
    let cipher =
        Aes256Gcm::new_from_slice(master_key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plain)
        .map_err(|e| StoreError::Crypto(e.to_string()))?;
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open_with_key(master_key: &[u8; 32], sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
    if sealed.len() < 12 {
        return Err(StoreError::Crypto("ciphertext truncated".into()));
    }
    let cipher =
        Aes256Gcm::new_from_slice(master_key).map_err(|e| StoreError::Crypto(e.to_string()))?;
    cipher
        .decrypt(Nonce::from_slice(&sealed[..12]), &sealed[12..])
        .map_err(|_| StoreError::Crypto("decryption failed".into()))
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

    /// A run of another device's messages this one could not read counts
    /// once, however often the stream is read; a new epoch starts again.
    #[test]
    fn a_run_is_counted_once_at_its_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(store.note_md_divergence("g", 3, 10).unwrap(), 1);
        assert_eq!(store.note_md_divergence("g", 3, 10).unwrap(), 1);
        assert_eq!(store.note_md_divergence("g", 3, 7).unwrap(), 1);
        assert_eq!(store.note_md_divergence("g", 3, 12).unwrap(), 2);
        assert_eq!(store.note_md_divergence("g", 4, 2).unwrap(), 1);
    }

    /// A store from before key packages were shared: each last-resort
    /// package it still has is claimed on the coordinator its row names, and
    /// nothing else is.
    #[test]
    fn a_store_from_before_claims_claims_its_last_resort_packages() {
        let dir = tempfile::tempdir().unwrap();
        let package = |kp_ref: &str, pk: &str, last_resort: bool| KeyPackageRecord {
            kp_ref: kp_ref.into(),
            coordinator_pubkey: pk.into(),
            kp_bytes: vec![1],
            priv_bytes: vec![2],
            is_last_resort: last_resort,
            consumed: false,
            created_at: 1,
        };
        {
            let store = CordnStore::open(dir.path()).unwrap();
            store
                .save_key_package(&package("lr-a", "aa", true))
                .unwrap();
            store
                .save_key_package(&package("lr-b", "bb", true))
                .unwrap();
            store
                .save_key_package(&package("one-use", "aa", false))
                .unwrap();
            store
                .save_key_package(&package("used-up", "aa", true))
                .unwrap();
            store
                .conn
                .execute(
                    "UPDATE key_packages SET consumed = 1 WHERE kp_ref = 'used-up'",
                    [],
                )
                .unwrap();
            store
                .conn
                .execute_batch("DROP TABLE key_package_claims")
                .unwrap();
        }
        let store = CordnStore::open(dir.path()).unwrap();
        assert_eq!(store.key_package_claims("lr-a").unwrap(), ["aa"]);
        assert_eq!(store.key_package_claims("lr-b").unwrap(), ["bb"]);
        assert!(store.key_package_claims("one-use").unwrap().is_empty());
        assert!(store.key_package_claims("used-up").unwrap().is_empty());
        assert_eq!(
            store.last_resort_key_package("aa").unwrap().unwrap().kp_ref,
            "lr-a"
        );
        assert_eq!(
            store.last_resort_key_package("bb").unwrap().unwrap().kp_ref,
            "lr-b"
        );
        // Made once: a claim dropped later is not made again on opening.
        store.drop_key_package_claim("lr-b", "bb").unwrap();
        drop(store);
        let store = CordnStore::open(dir.path()).unwrap();
        assert!(store.key_package_claims("lr-b").unwrap().is_empty());
    }

    #[test]
    fn purging_a_coordinator_takes_everything_it_held_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let coord = |pk: &str, is_default: bool, created_at: i64| CoordinatorRecord {
            pubkey: pk.into(),
            label: pk.into(),
            relays: vec![],
            is_default,
            created_at,
            relays_pinned: false,
            last_ok_at: None,
            last_error: None,
        };
        store.upsert_coordinator(&coord("aa", true, 1)).unwrap();
        store.upsert_coordinator(&coord("bb", false, 2)).unwrap();
        store.upsert_coordinator(&coord("cc", false, 3)).unwrap();
        let fill = |pk: &str, gid: &str| {
            let c = &store.conn;
            c.execute(
                "INSERT INTO groups (gid, coordinator_pubkey, epoch, last_cursor, fetch_cursor,
                 join_epoch, status, state_enc, created_at)
                 VALUES (?1, ?2, 0, 0, 0, 0, 'active', x'00', 0)",
                params![gid, pk],
            )
            .unwrap();
            c.execute(
                "INSERT INTO messages (gid, cursor, event_id, sender, kind, created_at, at_ms,
                 direction, content_enc, tags_enc) VALUES (?1, 1, 'e', 's', 9, 0, 0, 'in', x'00', x'00')",
                params![gid],
            )
            .unwrap();
            c.execute(
                "INSERT INTO outbound_echoes (sealed_b64, gid, event_id, kind, created_at,
                 content_enc, tags_enc) VALUES (?1, ?2, 'e', 9, 0, x'00', x'00')",
                params![format!("echo-{gid}"), gid],
            )
            .unwrap();
            c.execute(
                "INSERT INTO pending_commits (gid, sealed_b64, pre_epoch, pre_state_enc,
                 post_state_enc, status, followup_enc, created_at)
                 VALUES (?1, 'c', 0, x'00', x'00', 'pending', x'00', 0)",
                params![gid],
            )
            .unwrap();
            c.execute(
                "INSERT INTO key_packages (kp_ref, coordinator_pubkey, kp_bytes, priv_enc,
                 is_last_resort, created_at) VALUES (?1, ?2, x'00', x'00', 1, 0)",
                params![format!("kp-{gid}"), pk],
            )
            .unwrap();
            c.execute(
                "INSERT INTO welcomes (coordinator_pubkey, kp_ref, at_ms, welcome_b64, status)
                 VALUES (?1, ?2, 0, 'w', 'pending')",
                params![pk, gid],
            )
            .unwrap();
            c.execute(
                "INSERT INTO join_requests (coordinator_pubkey, gid, requester_pk, at_ms, status)
                 VALUES (?1, ?2, 'r', 0, 'pending')",
                params![pk, gid],
            )
            .unwrap();
            c.execute(
                "INSERT INTO acks (coordinator_pubkey, kind, gid, ref_id, at_ms)
                 VALUES (?1, 'k', ?2, 'r', 0)",
                params![pk, gid],
            )
            .unwrap();
        };
        fill("aa", "g1");
        fill("aa", "g2");
        fill("bb", "g3");

        let expected = CoordinatorPurge {
            groups: 2,
            key_packages: 2,
            invitations: 2,
        };
        assert_eq!(store.coordinator_purge_impact("AA").unwrap(), expected);
        assert_eq!(store.purge_coordinator("AA").unwrap(), expected);

        let rows = |sql: &str| -> i64 { store.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        for (table, left) in [
            ("groups", 1),
            ("messages", 1),
            ("outbound_echoes", 1),
            ("pending_commits", 1),
            ("key_packages", 1),
            ("welcomes", 1),
            ("join_requests", 1),
            ("acks", 1),
        ] {
            assert_eq!(
                rows(&format!("SELECT COUNT(*) FROM {table}")),
                left,
                "{table}"
            );
        }
        assert_eq!(rows("SELECT COUNT(*) FROM groups WHERE gid = 'g3'"), 1);
        // The oldest coordinator left takes over as the default.
        let left: Vec<(String, bool)> = store
            .coordinators()
            .unwrap()
            .into_iter()
            .map(|c| (c.pubkey, c.is_default))
            .collect();
        assert_eq!(left, vec![("bb".into(), true), ("cc".into(), false)]);
    }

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

        store.set_coordinator_label(&pk, " Hushwire Pro ").unwrap();
        assert_eq!(store.coordinators().unwrap()[0].label, "Hushwire Pro");
        store.set_coordinator_label(&pk, "").unwrap();
        assert_eq!(store.coordinators().unwrap()[0].label, "");
        assert!(
            store
                .set_coordinator_label(&"41".repeat(32), "missing")
                .is_err()
        );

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
            let raised = store
                .raise_read_marks(&ReadMarksDoc { marks }, "me")
                .unwrap();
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

    /// The account a resume would open is read with the check that says it
    /// can be: its public key and its own profile, not anyone else's; and
    /// none once its key file is gone.
    #[test]
    fn the_restorable_identity_is_the_saved_account_and_its_own_profile() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(restorable_identity(dir.path()), None);
        assert!(
            !crate::device_key::database_path(dir.path()).exists(),
            "looking makes no database"
        );

        let keys = NostrKeys::generate();
        let own = keys.public_key_hex().to_owned();
        {
            let store = CordnStore::open(dir.path()).unwrap();
            store.set_account(&keys, 1).unwrap();
        }
        let found = restorable_identity(dir.path()).unwrap();
        assert_eq!(found.pubkey, own);
        assert_eq!(found.details, ProfileDetails::default());

        {
            let store = CordnStore::open(dir.path()).unwrap();
            let profile = |name: &str| ProfileDetails {
                name: Some(name.into()),
                display_name: Some(format!("{name} D")),
                picture: Some(format!("https://example.com/{name}.png")),
                about: Some("about".into()),
                ..Default::default()
            };
            store
                .upsert_profile(&"bb".repeat(32), &profile("bob"), 2)
                .unwrap();
            store.upsert_profile(&own, &profile("alice"), 3).unwrap();
        }
        let found = restorable_identity(dir.path()).unwrap();
        assert_eq!(found.pubkey, own);
        assert_eq!(found.details.name.as_deref(), Some("alice"));
        assert_eq!(found.details.display_name.as_deref(), Some("alice D"));
        assert_eq!(
            found.details.picture.as_deref(),
            Some("https://example.com/alice.png")
        );
        assert_eq!(found.details.about, None, "only what the card shows");
        assert!(can_restore(dir.path()));

        fs::remove_file(dir.path().join("master.key")).unwrap();
        assert_eq!(restorable_identity(dir.path()), None);
        assert!(!can_restore(dir.path()));
    }

    #[test]
    fn group_infos_and_filtered_message_queries_skip_unrelated_encrypted_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let gid = "0123456789abcdef0123456789abcdef".to_string();
        let group = CordnGroup::create(&gid, &"22".repeat(32), None).unwrap();
        store
            .save_group(&GroupRecord {
                gid: gid.clone(),
                coordinator_pubkey: "33".repeat(32),
                epoch: 4,
                last_cursor: 12,
                fetch_cursor: 11,
                join_epoch: 1,
                status: "active".into(),
                metadata: Some(GroupMetadata {
                    name: "General".into(),
                    description: Some("Room".into()),
                    admin_pubkeys: vec!["22".repeat(32)],
                    icon: None,
                    image_url: None,
                    trailing: Vec::new(),
                }),
                state_bytes: group.snapshot().unwrap().into(),
                created_at: 1_700_000_000,
                unread_count: 2,
                mention_count: 1,
                last_read_cursor: 9,
                member_count: 3,
                other_member: None,
                behind_cursor: Some(8),
                branch: Some("stale".into()),
            })
            .unwrap();

        // Corrupt state_enc on disk to prove group_info/group_infos never open it.
        store
            .conn
            .execute(
                "UPDATE groups SET state_enc = X'000102' WHERE gid = ?1",
                params![gid],
            )
            .unwrap();
        assert!(store.load_group(&gid).is_err());

        let info = store.group_info(&gid).unwrap().unwrap();
        assert_eq!(info.gid, gid);
        assert_eq!(info.epoch, 4);
        assert_eq!(info.fetch_cursor, 11);
        assert_eq!(info.unread_count, 2);
        assert_eq!(info.behind_cursor, Some(8));
        assert_eq!(
            info.metadata.as_ref().map(|m| m.name.as_str()),
            Some("General")
        );
        assert_eq!(store.group_infos().unwrap(), vec![info]);

        store
            .insert_messages(&[
                MessageRecord {
                    gid: gid.clone(),
                    cursor: 1,
                    event_id: "sys-unreadable-1".into(),
                    sender: String::new(),
                    kind: KIND_SYSTEM,
                    created_at: 10,
                    at_ms: 10_000,
                    direction: "inbound".into(),
                    content: "notice".into(),
                    tags: vec![],
                    media_key: None,
                },
                MessageRecord {
                    gid: gid.clone(),
                    cursor: 2,
                    event_id: "ev-call".into(),
                    sender: "22".repeat(32),
                    kind: 25050,
                    created_at: 20,
                    at_ms: 20_000,
                    direction: "inbound".into(),
                    content: String::new(),
                    tags: vec![vec!["status".into(), "live".into()]],
                    media_key: None,
                },
            ])
            .unwrap();

        let counts = store.message_prefix_counts("sys-unreadable-").unwrap();
        assert_eq!(counts.get(&gid), Some(&1));

        let calls = store.messages_of_kind(25050).unwrap();
        assert_eq!(
            calls.get(&gid),
            Some(&vec![KindMessage {
                created_at: 20,
                tags: vec![vec!["status".into(), "live".into()]],
            }])
        );
    }

    #[test]
    fn a_window_of_messages_opens_only_the_newest_and_finds_one_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let gid = "0123456789abcdef0123456789abcdef".to_string();
        let message = |cursor: i64| MessageRecord {
            gid: gid.clone(),
            cursor,
            event_id: format!("e{cursor}"),
            sender: "22".repeat(32),
            kind: 9,
            created_at: cursor * 10,
            at_ms: cursor * 10_000,
            direction: "inbound".into(),
            content: format!("message {cursor}"),
            tags: vec![],
            media_key: None,
        };
        // Stored out of order: the relay's cursor orders them.
        store
            .insert_messages(&[message(3), message(1), message(5), message(2), message(4)])
            .unwrap();
        let cursors = |msgs: Vec<MessageRecord>| msgs.iter().map(|m| m.cursor).collect::<Vec<_>>();

        assert_eq!(cursors(store.latest_messages(&gid, 2).unwrap()), vec![4, 5]);
        assert_eq!(
            cursors(store.latest_messages(&gid, 50).unwrap()),
            vec![1, 2, 3, 4, 5]
        );
        assert_eq!(
            store.message(&gid, "e3").unwrap().unwrap().content,
            "message 3"
        );
        assert!(store.message(&gid, "missing").unwrap().is_none());
        assert_eq!(
            cursors(store.messages_from(&gid, "e3").unwrap()),
            vec![3, 4, 5]
        );
        assert_eq!(store.messages_since_count(&gid, "e3").unwrap(), Some(3));
        assert_eq!(store.messages_since_count(&gid, "e5").unwrap(), Some(1));
        assert_eq!(store.messages_since_count(&gid, "missing").unwrap(), None);
        assert_eq!(store.message_count(&gid).unwrap(), 5);
        assert_eq!(store.messages_after_cursor_count(&gid, 3).unwrap(), 2);
        assert_eq!(store.message_tags(&gid).unwrap().len(), 5);
        assert_eq!(
            store
                .messages_by_id(&gid, &["e2", "missing", "e4"])
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn the_media_cache_drops_the_files_used_longest_ago_past_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = CordnStore::open(dir.path()).unwrap();
        let cache = store.media_cache();
        let file = vec![7u8; 1000];
        for key in ["aa", "bb", "cc", "dd"] {
            cache.save(key, &file).unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (key, age) in [("aa", 4), ("bb", 3), ("cc", 2), ("dd", 1)] {
            fs::File::options()
                .write(true)
                .open(cache.path_for(key))
                .unwrap()
                .set_modified(old - std::time::Duration::from_secs(age))
                .unwrap();
        }
        // Reading the oldest makes it the newest.
        assert_eq!(cache.load("aa").unwrap().unwrap(), file);
        let each = cache.size() / 4;

        // Over a limit of three files: trimmed to three quarters of it.
        cache.trim_to(each * 3 - 1);
        assert!(cache.load("aa").unwrap().is_some(), "used just now");
        assert!(cache.load("bb").unwrap().is_none(), "used longest ago");
        assert!(cache.load("cc").unwrap().is_none());
        assert!(cache.load("dd").unwrap().is_some());

        assert_eq!(cache.clear(), each * 2);
        assert_eq!(cache.size(), 0);
    }
}
