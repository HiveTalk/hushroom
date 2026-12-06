//! The key this device's keychain holds for Hushroom, and the sealing of a
//! store's `master.key` under it.
//!
//! A store's `master.key` opens everything the store seals: the account's
//! secret key, every group's MLS state, every message. Written as it is, a
//! copy of the data folder is a copy of the account. So the program asks the
//! system's keychain for one more key, the device key, and gives it to this
//! module with [`install`]; a store opened after that keeps its `master.key`
//! sealed under it, and a copy of the folder alone opens nothing.
//!
//! This crate does not talk to a keychain itself. The desktop program does,
//! at start, and a process that installs no device key (every test, and a
//! system without a keychain) reads and writes `master.key` as plain bytes.
//!
//! The file keeps its name in both forms. A plain one is exactly 32 bytes; a
//! sealed one starts with [`SEALED_MAGIC`] and is longer, so a version of the
//! program from before this refuses it as corrupt instead of making a new key
//! over a store it cannot read.

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, RwLock};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::store::StoreError;

/// What a sealed `master.key` starts with.
const SEALED_MAGIC: &[u8] = b"hushroom-key-1\n";
/// What the device key is stretched with before it seals a `master.key`, so
/// the same device key can serve another purpose later under another label.
const SEAL_LABEL: &[u8] = b"hushroom master.key seal v1";

/// The 32 bytes the keychain holds. Wiped when dropped, and never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceKey(Zeroizing<[u8; 32]>);

impl DeviceKey {
    pub fn generate() -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(key.as_mut());
        Self(key)
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The key as a keychain stores it: 64 hex digits, which every keychain
    /// keeps unchanged where some treat raw bytes as text.
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(hex::encode(self.0.as_ref()))
    }

    /// Reads what [`DeviceKey::to_text`] wrote. `None` for anything else.
    pub fn from_text(text: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(text).ok()?.trim();
        if text.len() != 64 {
            return None;
        }
        let mut key = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(text, key.as_mut()).ok()?;
        Some(Self(key))
    }

    /// [`DeviceKey::from_text`] for text read out of a keychain, which it
    /// wipes: the copy the keychain handed over is not left in memory.
    pub fn take_text(text: Vec<u8>) -> Option<Self> {
        let text = Zeroizing::new(text);
        Self::from_text(&text)
    }

    fn cipher(&self) -> Result<Aes256Gcm, StoreError> {
        let mut seal_key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, self.0.as_ref())
            .expand(SEAL_LABEL, seal_key.as_mut())
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        Aes256Gcm::new_from_slice(seal_key.as_ref()).map_err(|e| StoreError::Crypto(e.to_string()))
    }

    fn seal(&self, master_key: &[u8; 32]) -> Result<Vec<u8>, StoreError> {
        let mut nonce = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce);
        let sealed = self
            .cipher()?
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: master_key,
                    aad: SEALED_MAGIC,
                },
            )
            .map_err(|e| StoreError::Crypto(e.to_string()))?;
        let mut file = Vec::with_capacity(SEALED_MAGIC.len() + nonce.len() + sealed.len());
        file.extend_from_slice(SEALED_MAGIC);
        file.extend_from_slice(&nonce);
        file.extend_from_slice(&sealed);
        Ok(file)
    }

    /// `None` when `sealed` was not sealed with this key.
    fn unseal(&self, sealed: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
        let rest = sealed.strip_prefix(SEALED_MAGIC)?;
        if rest.len() < 12 {
            return None;
        }
        let (nonce, sealed) = rest.split_at(12);
        let plain = Zeroizing::new(
            self.cipher()
                .ok()?
                .decrypt(
                    Nonce::from_slice(nonce),
                    Payload {
                        msg: sealed,
                        aad: SEALED_MAGIC,
                    },
                )
                .ok()?,
        );
        let mut key = Zeroizing::new([0u8; 32]);
        if plain.len() != key.len() {
            return None;
        }
        key.copy_from_slice(&plain);
        Some(key)
    }
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceKey(<redacted>)")
    }
}

/// What this process got from the keychain.
#[derive(Clone, Debug, Default)]
enum Installed {
    /// Nothing asked a keychain: a test, or a build that does not use one.
    #[default]
    NotAsked,
    Held(Arc<DeviceKey>),
    /// The keychain was asked and gave no key; the text says why.
    Refused(Arc<str>),
}

static INSTALLED: RwLock<Installed> = RwLock::new(Installed::NotAsked);

/// Gives this process the device key its keychain holds. Every store opened
/// afterwards seals its `master.key` under it.
pub fn install(key: DeviceKey) {
    *INSTALLED.write().unwrap() = Installed::Held(Arc::new(key));
}

/// Records that the keychain gave no key, and why, so a store whose
/// `master.key` is sealed can say so. Plain stores go on as they are.
pub fn install_refusal(reason: &str) {
    *INSTALLED.write().unwrap() = Installed::Refused(reason.into());
}

fn installed() -> Installed {
    INSTALLED.read().unwrap().clone()
}

/// How a data folder's `master.key` is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStorage {
    /// There is no `master.key` yet.
    None,
    /// The key is in the file as it is.
    File,
    /// The file is sealed under the keychain's device key.
    Keychain,
}

/// How `<dir>/master.key` is kept, without opening it.
pub fn key_storage(dir: &Path) -> KeyStorage {
    match read_key_file(&dir.join("master.key")) {
        Ok(KeyFile::Plain(_)) => KeyStorage::File,
        Ok(KeyFile::Sealed(_)) => KeyStorage::Keychain,
        _ => KeyStorage::None,
    }
}

/// Why the store in `dir` cannot be opened by this process, when the reason
/// is its key: the keychain gave none, or gave another than the one that
/// sealed it. `None` when the key is not what stands in the way.
pub fn locked_reason(dir: &Path) -> Option<String> {
    match read_key_file(&dir.join("master.key")) {
        Ok(KeyFile::Sealed(sealed)) => unseal_with_installed(&sealed).err().map(|e| e.to_string()),
        Ok(KeyFile::Missing) if has_database(dir) => Some(KEY_GONE.into()),
        _ => None,
    }
}

/// The store's database, which is only ever made after its key.
pub(crate) const DATABASE: &str = "staircase.sqlite3";

fn has_database(dir: &Path) -> bool {
    dir.join(DATABASE).is_file()
}

const KEY_GONE: &str = "Hushroom could not open the account saved on this device: its key file, \
     master.key, is missing from the data folder, and nothing else opens what is saved there. \
     Put the file back, or move the folder away to start again.";

enum KeyFile {
    Missing,
    Plain(Zeroizing<[u8; 32]>),
    Sealed(Vec<u8>),
}

fn read_key_file(path: &Path) -> Result<KeyFile, StoreError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(KeyFile::Missing),
        Err(error) => return Err(error.into()),
    };
    if bytes.starts_with(SEALED_MAGIC) {
        return Ok(KeyFile::Sealed(bytes.to_vec()));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    if bytes.len() != key.len() {
        return Err(StoreError::Invalid(
            "Corrupt master.key (expected 32 bytes)".into(),
        ));
    }
    key.copy_from_slice(&bytes);
    Ok(KeyFile::Plain(key))
}

const ANOTHER_KEY: &str = "Hushroom could not open the account saved in its data folder: the \
     folder's key was sealed with another keychain, as happens when the folder is copied from \
     another device or user account. It opens where it was made.";

fn unseal_with_installed(sealed: &[u8]) -> Result<Zeroizing<[u8; 32]>, StoreError> {
    match installed() {
        Installed::Held(device) => device
            .unseal(sealed)
            .ok_or_else(|| StoreError::Locked(ANOTHER_KEY.into())),
        Installed::Refused(reason) => Err(StoreError::Locked(format!(
            "Hushroom could not open the account saved on this device, because the system \
             keychain did not give it its storage key ({reason}). The account is still here: \
             start Hushroom again and allow the request."
        ))),
        Installed::NotAsked => Err(StoreError::Locked(
            "Hushroom could not open the account saved on this device: its key is sealed with \
             the system keychain, which this start of Hushroom did not ask."
                .into(),
        )),
    }
}

/// The `master.key` of the store in `root`, for reading only: nothing is
/// written, and a missing file is an error.
pub(crate) fn read_master_key(root: &Path) -> Result<Zeroizing<[u8; 32]>, StoreError> {
    match read_key_file(&root.join("master.key"))? {
        KeyFile::Plain(key) => Ok(key),
        KeyFile::Sealed(sealed) => unseal_with_installed(&sealed),
        KeyFile::Missing => Err(StoreError::Invalid("master.key is missing".into())),
    }
}

/// The `master.key` of the store in `root`, made if there is none. With a
/// device key installed, a new key is written sealed, and a plain one found
/// there is sealed in place.
pub(crate) fn open_master_key(root: &Path) -> Result<Zeroizing<[u8; 32]>, StoreError> {
    let device = match installed() {
        Installed::Held(device) => Some(device),
        _ => None,
    };
    open_master_key_with(root, device.as_deref())
}

pub(crate) fn open_master_key_with(
    root: &Path,
    device: Option<&DeviceKey>,
) -> Result<Zeroizing<[u8; 32]>, StoreError> {
    let path = root.join("master.key");
    match read_key_file(&path)? {
        KeyFile::Sealed(sealed) => match device {
            // The caller's key, where it gave one, as the installed one would be.
            Some(device) => device
                .unseal(&sealed)
                .ok_or_else(|| StoreError::Locked(ANOTHER_KEY.into())),
            None => unseal_with_installed(&sealed),
        },
        KeyFile::Plain(key) => {
            match device {
                Some(device) => match write_sealed(&path, device, &key) {
                    Ok(()) => tracing::info!("master.key is now sealed with the keychain's key"),
                    // The plain file is still whole, and still opens the store.
                    Err(error) => {
                        tracing::warn!(%error, "could not seal master.key; it stays as it was")
                    }
                },
                None => restrict_to_owner(&path),
            }
            Ok(key)
        }
        // A database without its key holds things only the lost key opens.
        // A new key would read none of them and would be written over the
        // one place a restored key file belongs.
        KeyFile::Missing if has_database(root) => Err(StoreError::Locked(KEY_GONE.into())),
        KeyFile::Missing => {
            let mut key = Zeroizing::new([0u8; 32]);
            rand::rng().fill_bytes(key.as_mut());
            match device {
                Some(device) => write_sealed(&path, device, &key)?,
                None => write_private(&path, key.as_ref())?,
            }
            Ok(key)
        }
    }
}

/// Puts the sealed form of `key` at `path`, replacing what is there only once
/// the new file is on disk and is known to open again.
fn write_sealed(path: &Path, device: &DeviceKey, key: &[u8; 32]) -> Result<(), StoreError> {
    let sealed = device.seal(key)?;
    let staged = path.with_extension("key.new");
    write_private(&staged, &sealed)?;
    let reread = fs::read(&staged)?;
    if device.unseal(&reread).as_deref() != Some(key) {
        let _ = fs::remove_file(&staged);
        return Err(StoreError::Crypto(
            "the sealed master.key did not open again".into(),
        ));
    }
    fs::rename(&staged, path)?;
    Ok(())
}

/// Writes a file only its owner can read, and waits for it to reach the disk.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    restrict_to_owner(path);
    Ok(())
}

/// Takes a file's read permission from everyone but its owner. Windows keeps
/// a profile's files from other accounts already.
fn restrict_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
            tracing::warn!(%error, "could not restrict master.key to its owner");
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> DeviceKey {
        DeviceKey::from_bytes([byte; 32])
    }

    #[test]
    fn a_device_key_survives_its_text_form_and_nothing_else_reads_as_one() {
        let device = DeviceKey::generate();
        let text = device.to_text();
        assert_eq!(text.len(), 64);
        assert!(DeviceKey::from_text(text.as_bytes()) == Some(device));
        assert!(DeviceKey::from_text(b"").is_none());
        assert!(DeviceKey::from_text(&[0xff; 64]).is_none());
        assert!(DeviceKey::from_text(&text.as_bytes()[..62]).is_none());
        assert!(DeviceKey::from_text("zz".repeat(32).as_bytes()).is_none());
        assert_eq!(format!("{:?}", key(7)), "DeviceKey(<redacted>)");
    }

    #[test]
    fn without_a_device_key_the_file_is_the_key_and_only_its_owner_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let made = open_master_key_with(dir.path(), None).unwrap();
        let file = fs::read(dir.path().join("master.key")).unwrap();
        assert_eq!(file.as_slice(), made.as_ref());
        assert_eq!(key_storage(dir.path()), KeyStorage::File);
        assert_eq!(open_master_key_with(dir.path(), None).unwrap(), made);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(dir.path().join("master.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_new_key_is_written_sealed_and_only_its_device_key_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(key_storage(dir.path()), KeyStorage::None);
        let made = open_master_key_with(dir.path(), Some(&key(1))).unwrap();
        let file = fs::read(dir.path().join("master.key")).unwrap();
        assert!(file.starts_with(SEALED_MAGIC));
        assert_ne!(file.len(), 32);
        assert!(!file.windows(32).any(|window| window == made.as_ref()));
        assert_eq!(key_storage(dir.path()), KeyStorage::Keychain);

        assert_eq!(
            open_master_key_with(dir.path(), Some(&key(1))).unwrap(),
            made
        );
        let other = open_master_key_with(dir.path(), Some(&key(2))).unwrap_err();
        assert!(matches!(other, StoreError::Locked(_)), "{other}");
        // A refusal leaves the file as it was, and makes no new key over it.
        assert_eq!(fs::read(dir.path().join("master.key")).unwrap(), file);
    }

    #[test]
    fn a_plain_key_is_sealed_in_place_and_stays_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let plain = open_master_key_with(dir.path(), None).unwrap();
        let sealed_now = open_master_key_with(dir.path(), Some(&key(3))).unwrap();
        assert_eq!(sealed_now, plain);
        assert_eq!(key_storage(dir.path()), KeyStorage::Keychain);
        assert!(!dir.path().join("master.key.new").exists());
        assert_eq!(
            open_master_key_with(dir.path(), Some(&key(3))).unwrap(),
            plain
        );
    }

    #[test]
    fn a_database_whose_key_file_is_gone_gets_no_new_key() {
        let dir = tempfile::tempdir().unwrap();
        open_master_key_with(dir.path(), None).unwrap();
        fs::write(dir.path().join(DATABASE), b"what the lost key sealed").unwrap();
        fs::remove_file(dir.path().join("master.key")).unwrap();

        let error = open_master_key_with(dir.path(), Some(&key(6))).unwrap_err();
        assert!(matches!(error, StoreError::Locked(_)), "{error}");
        assert!(open_master_key_with(dir.path(), None).is_err());
        assert!(!dir.path().join("master.key").exists());
        assert!(locked_reason(dir.path()).unwrap().contains("master.key"));

        // Without a database there is nothing to lose, and a key is made.
        fs::remove_file(dir.path().join(DATABASE)).unwrap();
        assert_eq!(locked_reason(dir.path()), None);
        open_master_key_with(dir.path(), None).unwrap();
    }

    #[test]
    fn a_damaged_sealed_key_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        open_master_key_with(dir.path(), Some(&key(4))).unwrap();
        let path = dir.path().join("master.key");
        let whole = fs::read(&path).unwrap();
        for cut in [SEALED_MAGIC.len(), SEALED_MAGIC.len() + 5, whole.len() - 1] {
            fs::write(&path, &whole[..cut]).unwrap();
            let error = open_master_key_with(dir.path(), Some(&key(4))).unwrap_err();
            assert!(matches!(error, StoreError::Locked(_)), "{error}");
        }
        let mut flipped = whole.clone();
        *flipped.last_mut().unwrap() ^= 1;
        fs::write(&path, &flipped).unwrap();
        assert!(open_master_key_with(dir.path(), Some(&key(4))).is_err());
        // Neither 32 bytes nor sealed: what a version before sealing would say.
        fs::write(&path, b"short").unwrap();
        let error = open_master_key_with(dir.path(), Some(&key(4))).unwrap_err();
        assert!(matches!(error, StoreError::Invalid(_)), "{error}");
    }
}
