//! Which folders under the data root hold which saved account, and how a
//! start finds the one it is asked for.
//!
//! Each account keeps its key, database and media in its own folder,
//! `<root>/accounts/<pubkey>/` with the pubkey in lowercase hex. The
//! single-account layout's `account/` and `staircase/` folders are still
//! read where they are — a start that does not hold the folder's lock
//! cannot move them — and `adopt_accounts` moves them under the lock at
//! startup.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use hushroom_cordn::device_key::KeyStorage;
use hushroom_cordn::nostr::bech32::encode_npub;
use hushroom_cordn::nostr::profiles::ProfileDetails;
use hushroom_cordn::runtime::RuntimeError;
use hushroom_cordn::store::{self, InspectedAccount, StoreError};

use super::own_picture;
use crate::chat::SavedAccount;

/// The folder the single-account layout kept the account in.
const ACCOUNT_DIR: &str = "account";

/// That folder's name up to 0.0.7.
const ACCOUNT_DIR_BEFORE: &str = "staircase";

/// The folder the per-account layout keeps every account's folder in.
const ACCOUNTS_DIR: &str = "accounts";

/// The file naming the account a start resumes without asking.
const LAST_ACCOUNT: &str = "last-account";

fn is_account_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn normalized_pubkey(pubkey: &str) -> Option<String> {
    let normalized = pubkey.trim().to_ascii_lowercase();
    is_account_name(&normalized).then_some(normalized)
}

/// The folder `pubkey`'s account keeps under `root`, when `pubkey` names
/// one: `accounts/<pubkey>` in lowercase hex. `None` for anything else.
pub fn account_dir(root: &Path, pubkey: &str) -> Option<PathBuf> {
    Some(root.join(ACCOUNTS_DIR).join(normalized_pubkey(pubkey)?))
}

/// Where `pubkey`'s saved account actually lives on disk under `root`:
/// `accounts/<pubkey>`, or the legacy folder still holding it when the
/// per-account migration could not move it.
pub fn existing_account_dir(root: &Path, pubkey: &str) -> Option<PathBuf> {
    target_dir(root, pubkey, true).ok()
}

/// The folder the single-account layout kept the account in: `account`
/// where it is, `staircase` where only that has not been brought over.
/// Callers open it only after checking it is a real directory.
fn legacy_dir(root: &Path) -> PathBuf {
    let now = root.join(ACCOUNT_DIR);
    if now.symlink_metadata().is_ok() {
        return now;
    }
    let before = root.join(ACCOUNT_DIR_BEFORE);
    if before.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        before
    } else {
        now
    }
}

/// Both folders the single-account layout may have left, in preference
/// order: `account` first, `staircase` where it was never brought over.
/// A link is never an account folder.
fn legacy_dirs(root: &Path) -> Vec<PathBuf> {
    [ACCOUNT_DIR, ACCOUNT_DIR_BEFORE]
        .iter()
        .map(|name| root.join(name))
        .filter(|dir| dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()))
        .collect()
}

fn last_account_path(root: &Path) -> PathBuf {
    root.join(LAST_ACCOUNT)
}

/// What the `last-account` file names, when it names an identity at all.
fn raw_last_account(root: &Path) -> Option<String> {
    normalized_pubkey(&std::fs::read_to_string(last_account_path(root)).ok()?)
}

fn marker_exists(root: &Path) -> bool {
    last_account_path(root).symlink_metadata().is_ok()
}

fn dir_is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false)
}

/// Where `normalized`'s account folder is when one exists: its slot under
/// `accounts/`, or the legacy folder still holding it where the
/// per-account migration has not run. The `accounts/` container and the
/// named slot must be real directories — a file or a link there is an
/// error, never something to read through or rename onto — while a
/// linked legacy folder is simply not an account.
fn locate_account_dir(root: &Path, normalized: &str) -> io::Result<Option<PathBuf>> {
    let not_a_dir = |what: &str| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the {what} is not a real directory"),
        )
    };
    let accounts = root.join(ACCOUNTS_DIR);
    if let Ok(meta) = accounts.symlink_metadata()
        && !meta.is_dir()
    {
        return Err(not_a_dir("accounts folder"));
    }
    let slot = accounts.join(normalized);
    if let Ok(meta) = slot.symlink_metadata() {
        if !meta.is_dir() {
            return Err(not_a_dir("account folder"));
        }
        return Ok(Some(slot));
    }
    Ok(legacy_dirs(root)
        .into_iter()
        .find(|dir| store::saved_pubkey(dir).as_deref() == Some(normalized)))
}

/// The account folder a start for `pubkey` opens: its own under
/// `accounts/`, or the legacy folder that still holds it where the
/// per-account migration has not run. An existing `accounts/<pubkey>`
/// folder is the answer whatever is inside it — a store that cannot be
/// opened fails there and is never swapped for a legacy folder or a new
/// one. With `existing_only` a start that finds nothing saved is refused.
pub(super) fn target_dir(
    root: &Path,
    pubkey: &str,
    existing_only: bool,
) -> Result<PathBuf, RuntimeError> {
    let normalized = normalized_pubkey(pubkey)
        .ok_or_else(|| RuntimeError::Invalid("Invalid saved account public key".into()))?;
    let Some(dir) = locate_account_dir(root, &normalized)
        .map_err(|error| RuntimeError::Invalid(error.to_string()))?
    else {
        return if existing_only {
            Err(RuntimeError::Invalid(
                "No saved identity was found on this device.".into(),
            ))
        } else {
            Ok(root.join(ACCOUNTS_DIR).join(&normalized))
        };
    };
    // A folder that exists is never written into for another identity:
    // its row must name this one, and a folder whose row cannot be read
    // is not something a sign-in may treat as empty.
    if let Some(owner) = store::saved_pubkey(&dir) {
        if owner != normalized {
            return Err(StoreError::Locked(
                "This account folder contains a different identity. Its data has been left untouched."
                    .into(),
            )
            .into());
        }
    } else if !dir_is_empty(&dir) || existing_only {
        return Err(StoreError::Locked(
            "The identity in this account folder could not be read. Its data has been left untouched."
                .into(),
        )
        .into());
    }
    Ok(dir)
}

/// Notes `pubkey` as the account a start resumes, written whole or not at
/// all: a fresh sibling temp file, then one rename. I/O failures are
/// logged without the key.
pub(super) fn note_last_account(root: &Path, pubkey: &str) {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let Some(normalized) = normalized_pubkey(pubkey) else {
        return;
    };
    for _ in 0..100 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = root.join(format!("{LAST_ACCOUNT}.tmp-{}-{seq}", std::process::id()));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                tracing::warn!(%error, "could not note the last account");
                return;
            }
        };
        if let Err(error) = file.write_all(format!("{normalized}\n").as_bytes()) {
            tracing::warn!(%error, "could not note the last account");
            // The handle goes first: Windows will not unlink an open file.
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        drop(file);
        if let Err(error) = std::fs::rename(&tmp, last_account_path(root)) {
            tracing::warn!(%error, "could not note the last account");
            let _ = std::fs::remove_file(&tmp);
        }
        return;
    }
}

/// Forgets `pubkey` as the last account when the marker names it, and
/// makes sure `accounts/` exists so a legacy-only layout does not resume
/// the account that was just signed out of by itself.
pub(crate) fn clear_last_account(root: &Path, pubkey: &str) {
    let normalized = normalized_pubkey(pubkey).unwrap_or_default();
    let marked = std::fs::read_to_string(last_account_path(root))
        .map(|marked| marked.trim().eq_ignore_ascii_case(&normalized))
        .unwrap_or(false);
    if marked && let Err(error) = std::fs::remove_file(last_account_path(root)) {
        tracing::warn!(%error, "could not clear the last account");
    }
    if let Err(error) = std::fs::create_dir_all(root.join(ACCOUNTS_DIR)) {
        tracing::warn!(%error, "could not mark the accounts folder");
    }
}

/// Gives the account's folder and the database in it the names they have
/// since 0.0.8, where they still have those of 0.0.7 and earlier, and says
/// what it renamed. Nothing is copied or rewritten: each is one rename, so a
/// start cut short leaves the account whole under one name or the other.
///
/// Only for a start that holds the lock on `root`, before anything opens the
/// account: a folder cannot be renamed under another running Hushroom. What
/// cannot be renamed is left where it is and used there.
pub fn adopt_names(root: &Path) -> Vec<&'static str> {
    let mut renamed = Vec::new();
    let now = root.join(ACCOUNT_DIR);
    let before = root.join(ACCOUNT_DIR_BEFORE);
    let real_dir = |dir: &Path| dir.symlink_metadata().is_ok_and(|meta| meta.is_dir());
    if now.symlink_metadata().is_err() && real_dir(&before) {
        match std::fs::rename(&before, &now) {
            Ok(()) => renamed.push("the account's folder"),
            Err(error) => {
                tracing::warn!(%error, "the account's folder keeps its earlier name");
            }
        }
    }
    let legacy = legacy_dir(root);
    if real_dir(&legacy) {
        match store::adopt_database_name(&legacy) {
            Ok(true) => renamed.push("the account's database"),
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, "the account's database keeps its earlier name")
            }
        }
    }
    renamed
}

/// Moves each legacy single-account folder under `accounts/<pubkey>/`,
/// where `pubkey` is the plain account row's — read without its key, so a
/// locked account moves too. Only for a start that holds the lock on
/// `root`, right after [`adopt_names`]. Nothing is copied: each move is one
/// rename of the whole folder, empty folders are removed, and a folder
/// whose identity cannot be read, or whose destination already exists —
/// even an empty one — is left where it is. Returns whether anything moved.
pub fn adopt_accounts(root: &Path) -> bool {
    let accounts_root = root.join(ACCOUNTS_DIR);
    if let Ok(meta) = accounts_root.symlink_metadata()
        && !meta.is_dir()
    {
        tracing::warn!(
            dir = %accounts_root.display(),
            "the accounts folder is not a real directory; legacy accounts stay where they are"
        );
        return false;
    }
    let accounts_preexisting = accounts_root.symlink_metadata().is_ok();
    let mut migrated = false;
    for legacy in legacy_dirs(root) {
        let Ok(meta) = std::fs::symlink_metadata(&legacy) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if dir_is_empty(&legacy) {
            // What an old set-aside left behind: nothing to keep.
            if let Err(error) = std::fs::remove_dir(&legacy) {
                tracing::warn!(%error, dir = %legacy.display(), "an empty legacy account folder stays");
            }
            continue;
        }
        let Some(pubkey) = store::saved_pubkey(&legacy) else {
            tracing::warn!(
                dir = %legacy.display(),
                "the legacy account's identity could not be read; it was left where it is"
            );
            continue;
        };
        let destination = accounts_root.join(&pubkey);
        if destination.symlink_metadata().is_ok() {
            tracing::warn!(
                dir = %legacy.display(),
                "a legacy account's folder already exists under accounts/; it was left where it is"
            );
            continue;
        }
        let moved = std::fs::create_dir_all(&accounts_root)
            .and_then(|()| std::fs::rename(&legacy, &destination));
        if let Err(error) = moved {
            tracing::warn!(%error, dir = %legacy.display(), "a legacy account's folder stays where it is");
            continue;
        }
        migrated = true;
        // A legacy-only install resumes as it did; where accounts/ was
        // already about, a leftover folder does not take over the marker,
        // and one a sign-out cleared stays cleared.
        if !accounts_preexisting && !marker_exists(root) {
            note_last_account(root, &pubkey);
        }
    }
    migrated
}

/// The account folder an inspection of `dir` gives the sign-in screen:
/// its row, profile and why it cannot open. `None` when `dir` holds no
/// account at all — or a nonempty folder whose row cannot be read under a
/// name that is not an account's, which no picker row can name.
fn slot_account(dir: &Path) -> Option<SavedAccount> {
    if let Some(InspectedAccount {
        pubkey,
        details,
        locked_reason,
    }) = store::inspect_account_dir(dir)
    {
        // A slot named for one account whose database belongs to another
        // is locked under the folder's own name: none of the other
        // account's details are shown for it.
        let name = dir.file_name()?.to_str()?;
        if is_account_name(name) && !pubkey.eq_ignore_ascii_case(name) {
            let mut account = saved_account_from(name, &ProfileDetails::default());
            account.locked_reason =
                Some("this folder holds a different account's data; it was left untouched".into());
            return Some(account);
        }
        let mut account = saved_account_from(&pubkey, &details);
        account.locked_reason = locked_reason;
        account.picture_file = account
            .picture
            .as_deref()
            .and_then(|url| own_picture::find(dir, url));
        return Some(account);
    }
    // No readable row: a named slot that is not empty is locked under its
    // folder's name — never another account's metadata — while an empty
    // one is no account and may be reused by a new sign-in. `dir_is_empty`,
    // not "no database or key": a folder holding only stray files is as
    // locked as `target_dir` treats it, never invisible.
    let name = dir.file_name()?.to_str()?;
    if !is_account_name(name) || dir_is_empty(dir) {
        return None;
    }
    let mut account = saved_account_from(name, &ProfileDetails::default());
    account.locked_reason = Some(
        store::locked_reason(dir).unwrap_or_else(|| "its saved account could not be read".into()),
    );
    Some(account)
}

/// The entries of `accounts/` when it is a real directory. A link or a
/// file in its place is never read through: the picker's scan, the key
/// storage check and the picture sweep all take this answer.
fn accounts_entries(root: &Path) -> Option<std::fs::ReadDir> {
    let dir = root.join(ACCOUNTS_DIR);
    dir.symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
        .then(|| std::fs::read_dir(&dir).ok())
        .flatten()
}

/// The accounts saved on this device, for the sign-in screen: every
/// `accounts/<pubkey>/` folder, plus any legacy folder the migration has
/// not reached — once, when both name the same identity. The account
/// `last-account` names comes first even when it is locked, then the ones
/// that open by their database's age, then the locked ones.
pub fn saved_accounts(root: &Path) -> Vec<SavedAccount> {
    let mut found: Vec<(PathBuf, SavedAccount)> = Vec::new();
    let mut seen = HashSet::new();
    let collect =
        |dir: &Path, found: &mut Vec<(PathBuf, SavedAccount)>, seen: &mut HashSet<String>| {
            if let Some(account) = slot_account(dir)
                && seen.insert(account.pubkey.clone())
            {
                found.push((dir.to_path_buf(), account));
            }
        };
    if let Some(entries) = accounts_entries(root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let is_slot = name.to_str().is_some_and(is_account_name)
                && entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_slot {
                collect(&entry.path(), &mut found, &mut seen);
            }
        }
    }
    for legacy in legacy_dirs(root) {
        // A canonical slot that exists — even an empty or unreadable one —
        // is this identity's route; the legacy copy stays on disk,
        // unlisted, rather than offering a second answer for it.
        if store::saved_pubkey(&legacy)
            .and_then(|pk| account_dir(root, &pk))
            .is_some_and(|slot| slot.symlink_metadata().is_ok())
        {
            continue;
        }
        collect(&legacy, &mut found, &mut seen);
    }

    let last = raw_last_account(root);
    for (_, account) in &mut found {
        account.last_used = last.as_deref() == Some(account.pubkey.as_str());
    }
    found.sort_by(|(dir_a, a), (dir_b, b)| {
        let mtime = |dir: &Path| {
            std::fs::metadata(store::database_path(dir))
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH)
        };
        b.last_used
            .cmp(&a.last_used)
            .then_with(|| a.is_locked().cmp(&b.is_locked()))
            .then_with(|| mtime(dir_b).cmp(&mtime(dir_a)))
            .then_with(|| a.pubkey.cmp(&b.pubkey))
    });
    found.into_iter().map(|(_, account)| account).collect()
}

/// The account a start resumes without asking: the one `last-account`
/// names, when it still opens.
pub fn last_account(root: &Path) -> Option<String> {
    let pubkey = raw_last_account(root)?;
    let dir = locate_account_dir(root, &pubkey).ok()??;
    let account = slot_account(&dir)?;
    (account.pubkey == pubkey && !account.is_locked()).then_some(account.pubkey)
}

/// The account a start resumes without asking when no `last-account`
/// says: the last account's, or — only while no `accounts/` folder
/// exists, so a legacy-only layout that was signed out of does not log
/// itself back in — a sole resumable legacy account's.
pub fn startup_account(root: &Path) -> Option<String> {
    if let Some(pubkey) = last_account(root) {
        return Some(pubkey);
    }
    if root.join(ACCOUNTS_DIR).symlink_metadata().is_ok() {
        return None;
    }
    let mut resumable = std::collections::BTreeSet::new();
    for dir in legacy_dirs(root) {
        // As in `saved_accounts`: a canonical slot that exists, even an
        // empty or unreadable one, is this identity's route.
        if store::saved_pubkey(&dir)
            .and_then(|pk| account_dir(root, &pk))
            .is_some_and(|slot| slot.symlink_metadata().is_ok())
        {
            continue;
        }
        if let Some(account) = slot_account(&dir)
            && !account.is_locked()
        {
            resumable.insert(account.pubkey);
        }
    }
    match resumable.len() {
        1 => resumable.into_iter().next(),
        _ => None,
    }
}

/// Sets the locked account `pubkey` aside so another can take its place:
/// its folder is renamed beside itself and the new path returned. Only a
/// locked account is set aside — one that opens, or a folder that is not
/// there, is refused — and `last-account` is cleared when it named it.
/// Nothing is deleted and no placeholder is left behind.
pub fn set_aside(root: &Path, pubkey: &str) -> io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    let normalized = normalized_pubkey(pubkey)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "Invalid saved account public key"))?;
    let dir = locate_account_dir(root, &normalized)?.ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidInput,
            "no saved account folder names this identity",
        )
    })?;
    let locked = slot_account(&dir)
        .is_some_and(|account| account.pubkey == normalized && account.is_locked());
    if !locked {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "the saved account opens; there is nothing to set aside",
        ));
    }
    let parent = dir.parent().unwrap_or(root);
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(ACCOUNT_DIR);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut aside = parent.join(format!("{name}.set-aside-{stamp}"));
    let mut again = 1;
    while aside.symlink_metadata().is_ok() {
        again += 1;
        aside = parent.join(format!("{name}.set-aside-{stamp}-{again}"));
    }
    std::fs::rename(&dir, &aside)?;
    clear_last_account(root, &normalized);
    Ok(aside)
}

/// How the saved accounts under `root` keep their keys between them:
/// keychain-sealed when any folder's `master.key` is, a plain file when
/// any has one, none when no account is saved yet.
pub fn key_storage(root: &Path) -> KeyStorage {
    let mut result = KeyStorage::None;
    let mut consider = |dir: &Path| match hushroom_cordn::device_key::key_storage(dir) {
        KeyStorage::Keychain => result = KeyStorage::Keychain,
        KeyStorage::File if result == KeyStorage::None => result = KeyStorage::File,
        _ => {}
    };
    if let Some(entries) = accounts_entries(root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_str().is_some_and(is_account_name)
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                consider(&entry.path());
            }
        }
    }
    for legacy in legacy_dirs(root) {
        consider(&legacy);
    }
    result
}

/// How the account `pubkey`'s folder under `root` keeps its key, when it
/// has one.
pub fn account_key_storage(root: &Path, pubkey: &str) -> KeyStorage {
    target_dir(root, pubkey, true)
        .map(|dir| hushroom_cordn::device_key::key_storage(&dir))
        .unwrap_or(KeyStorage::None)
}

/// Removes the small copies of account pictures the sign-in screen keeps,
/// across every saved account's folder and any legacy one.
pub fn forget_kept_picture(root: &Path) {
    if let Some(entries) = accounts_entries(root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_str().is_some_and(is_account_name)
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                own_picture::forget(&entry.path());
            }
        }
    }
    for legacy in legacy_dirs(root) {
        own_picture::forget(&legacy);
    }
}

/// The identity a legacy folder still holds, `account` preferred over
/// `staircase`: for adopting a legacy layout pin.
pub fn legacy_pubkey(root: &Path) -> Option<String> {
    legacy_dirs(root)
        .iter()
        .find_map(|dir| store::saved_pubkey(dir))
}

/// What the sign-in screen shows of the account `pubkey` whose own profile
/// is `details`: its display name, else its name, and its npub (or the key
/// as it is, should it not make one).
fn saved_account_from(pubkey: &str, details: &ProfileDetails) -> SavedAccount {
    let npub = encode_npub(pubkey).unwrap_or_else(|| pubkey.to_owned());
    let filled = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    SavedAccount {
        pubkey: pubkey.to_owned(),
        name: filled(&details.display_name).or_else(|| filled(&details.name)),
        short_npub: super::short_npub(&npub),
        picture: filled(&details.picture),
        picture_file: None,
        locked_reason: None,
        last_used: false,
    }
}
