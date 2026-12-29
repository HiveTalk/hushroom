//! Asks the system keychain for Hushroom's device key before anything opens
//! the saved account.
//!
//! The account's store keeps its `master.key` sealed under that key (see
//! `hushroom_cordn::device_key`), so a copy of the data folder alone opens
//! nothing. The keychain is the macOS login keychain, Windows Credential
//! Manager, or the Secret Service on Linux. One item, named `ITEM`, serves
//! every data folder of this user on this device.
//!
//! macOS is reached through GPUI's credential calls. Windows and Linux are
//! called here, because GPUI names what it stores there as Zed's (the label
//! "zed-github-account", the target "zed:url=..."), and a person tidying
//! their keychain would take the only key to their account for a leftover of
//! another program.
//!
//! Where the keychain gives no key, a store that was never sealed goes on as
//! a plain file, and one that was sealed says why it cannot be opened: no
//! path here makes a new key over a sealed store, and none writes where a
//! read found a key.
//!
//! Two starts that both found no key must not each store their own, or one
//! of them seals a store under a key nothing holds any more. macOS keeps the
//! first of two writes. The Secret Service is given a second item instead of
//! a replacement, and a read takes the one stored first. Windows replaces,
//! so there the first key depends on a lock every start of this user shares;
//! the lock is taken on every system.

use std::path::{Path, PathBuf};

use gpui::AsyncApp;
use hushroom_core::cordn::device_key::{self, DeviceKey, KeyStorage};

use crate::build_info::{self, Channel};

/// The keychain item's name: what macOS shows when it asks, and what the
/// item is listed under in Keychain Access, Credential Manager and the
/// Linux keyring's viewer.
const ITEM: &str = "Hushroom storage key";
/// The account the item is stored for. The Secret Service has no such
/// field: an item there is told by its attributes.
#[cfg(not(target_os = "linux"))]
const ACCOUNT: &str = "Hushroom";

/// Of the keys a keychain holds for Hushroom, each with when it was stored,
/// the one every start takes: the first stored. Where two were stored at the
/// same moment, their bytes decide, so that two starts never differ.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn first_stored(mut stored: Vec<(std::time::Duration, Vec<u8>)>) -> Option<Vec<u8>> {
    stored.sort();
    stored.into_iter().next().map(|(_, secret)| secret)
}

/// The Secret Service: GNOME Keyring, KWallet and the like.
#[cfg(target_os = "linux")]
mod secret_service {
    /// What the item is found by. The label is only what a person reads.
    const ATTRIBUTES: [(&str, &str); 2] = [
        ("application", "org.hivetalk.Hushroom"),
        ("purpose", "storage-key"),
    ];

    pub async fn read() -> anyhow::Result<Option<Vec<u8>>> {
        let keyring = oo7::Keyring::new().await?;
        keyring.unlock().await?;
        let mut stored = Vec::new();
        for item in keyring.search_items(&ATTRIBUTES).await? {
            item.unlock().await?;
            let secret = item.secret().await?;
            stored.push((item.created().await?, secret.as_bytes().to_vec()));
        }
        Ok(super::first_stored(stored))
    }

    pub async fn write(secret: Vec<u8>) -> anyhow::Result<()> {
        let keyring = oo7::Keyring::new().await?;
        keyring.unlock().await?;
        // Never in place of an item that is there: a key another start
        // stored may already seal its folder. A second item is harmless,
        // since every read takes the first.
        keyring
            .create_item(super::ITEM, &ATTRIBUTES, secret, false)
            .await?;
        Ok(())
    }
}

/// Windows Credential Manager, where the item is a generic credential.
#[cfg(windows)]
mod credential_manager {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree,
        CredReadW, CredWriteW,
    };
    use windows::core::{PCWSTR, PWSTR};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn read() -> anyhow::Result<Option<Vec<u8>>> {
        let target = wide(super::ITEM);
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `target` is a NUL-terminated string that outlives the
        // call, and `credential` is a valid place for the result.
        let read = unsafe {
            CredReadW(
                PCWSTR::from_raw(target.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut credential,
            )
        };
        if let Err(error) = read {
            // Only "there is none" is no key; anything else is not known.
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(None);
            }
            return Err(error.into());
        }
        if credential.is_null() {
            return Ok(None);
        }
        // SAFETY: `CredReadW` succeeded, so `credential` points to a
        // `CREDENTIALW` whose blob is readable for its stated size, until
        // `CredFree` below.
        let secret = unsafe {
            let held = &*credential;
            let secret = if held.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(held.CredentialBlob, held.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(credential as *const _ as _);
            secret
        };
        Ok(Some(secret))
    }

    /// Replaces an item that is there, so it is only called under the
    /// first-use lock, after a read under that lock found none.
    pub fn write(secret: &[u8]) -> anyhow::Result<()> {
        let mut target = wide(super::ITEM);
        let mut user = wide(super::ACCOUNT);
        let credential = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR::from_raw(target.as_mut_ptr()),
            CredentialBlobSize: secret.len() as u32,
            CredentialBlob: secret.as_ptr() as *mut _,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR::from_raw(user.as_mut_ptr()),
            ..CREDENTIALW::default()
        };
        // SAFETY: every pointer in `credential` is to memory that outlives
        // the call, and the blob is `secret.len()` bytes long.
        unsafe { CredWriteW(&credential, 0)? };
        Ok(())
    }
}

/// `off` keeps Hushroom from asking the keychain at all; `on` makes a
/// development build ask too.
const SWITCH: &str = "HUSHROOM_KEYCHAIN";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// Ask the keychain, and seal with what it gives.
    Ask,
    /// Don't ask, and say nothing: stores stay plain files.
    Leave,
    /// Don't ask because the person said so; a sealed store names the switch.
    Off,
}

/// A release asks. A build from a checkout asks only for a folder a release
/// already sealed: macOS lets a keychain item be read without a prompt only
/// by the program that made it, and tells builds without a developer
/// certificate apart by their exact bytes, so every rebuild would be asked
/// for the login password.
fn plan(switch: Option<&str>, release: bool, storage: KeyStorage) -> Plan {
    match switch.map(str::trim) {
        Some("off" | "0" | "no" | "false") => Plan::Off,
        Some("on" | "1" | "yes" | "true") => Plan::Ask,
        _ if release || storage == KeyStorage::Keychain => Plan::Ask,
        _ => Plan::Leave,
    }
}

trait Keychain {
    /// Held while the first key is made and stored.
    type FirstUse;

    async fn read(&self) -> anyhow::Result<Option<Vec<u8>>>;
    /// Stores `secret` where there was none. On macOS and Linux a key that
    /// another start of Hushroom stored in the meantime stays the one that
    /// is read; on Windows this replaces it, which is why it is only called
    /// under `first_use`.
    async fn write(&self, secret: &[u8]) -> anyhow::Result<()>;
    /// Waits until no other start of Hushroom for this user is making the
    /// first key.
    async fn first_use(&self) -> anyhow::Result<Self::FirstUse>;
}

struct System<'a>(&'a AsyncApp, &'a Path);

/// The lock's file: beside the default data folder whichever folder this
/// start uses, because the keychain item is one per user.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn first_use_lock(_root: &Path) -> anyhow::Result<PathBuf> {
    let folder = hushroom_core::user_directory()
        .ok_or_else(|| anyhow::anyhow!("there is no application data directory"))?;
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join("keychain.lock"))
}

/// Android has no `directories` home to ask, so the start's own data folder
/// is the per-user place for the lock — it is the only one the install has.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn first_use_lock(root: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    Ok(root.join("keychain.lock"))
}

/// Waits for the lock on `path` and returns the open file that holds it.
/// Closing the file lets go, as does the end of the process.
fn lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

impl Keychain for System<'_> {
    /// `None` only on macOS, whose keychain keeps the first of two writes
    /// by itself: there a lock that cannot be taken is no reason to leave
    /// the key unsealed.
    type FirstUse = Option<std::fs::File>;

    async fn first_use(&self) -> anyhow::Result<Option<std::fs::File>> {
        tracing::info!("the keychain holds no storage key yet; making the first one");
        // Waiting for another start is not for the thread that draws.
        let root = self.1.to_path_buf();
        let locked = self
            .0
            .background_executor()
            .spawn(async move { anyhow::Ok(lock_file(&first_use_lock(&root)?)?) })
            .await;
        match locked {
            Ok(file) => Ok(Some(file)),
            Err(error) if cfg!(target_os = "macos") => {
                tracing::warn!(%error, "no first-use lock; the keychain keeps the first key itself");
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    // The keychains may ask the person something and wait for the answer,
    // so none of this runs on the thread that draws.
    async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
        #[cfg(target_os = "linux")]
        {
            let read = self.0.background_executor().spawn(secret_service::read());
            read.await
        }
        #[cfg(windows)]
        {
            let read = self
                .0
                .background_executor()
                .spawn(async { credential_manager::read() });
            read.await
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let read = self
                .0
                .background_executor()
                .spawn(async { crate::platform_hooks::read_keystore() });
            read.await
        }
        #[cfg(not(any(target_os = "linux", windows, target_os = "android", target_os = "ios")))]
        {
            let read = self.0.update(|cx| cx.read_credentials(ITEM));
            Ok(read.await?.map(|(_, secret)| secret))
        }
    }

    async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let write = self
                .0
                .background_executor()
                .spawn(secret_service::write(secret.to_vec()));
            write.await
        }
        #[cfg(windows)]
        {
            let secret = secret.to_vec();
            let write = self
                .0
                .background_executor()
                .spawn(async move { credential_manager::write(&secret) });
            write.await
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let secret = secret.to_vec();
            let write = self
                .0
                .background_executor()
                .spawn(async move { crate::platform_hooks::write_keystore(&secret) });
            write.await
        }
        #[cfg(target_os = "macos")]
        {
            let write = self
                .0
                .update(|cx| cx.write_credentials_if_not_exists(ITEM, ACCOUNT, secret));
            write.await.map(|_| ())
        }
        #[cfg(not(any(
            target_os = "linux",
            windows,
            target_os = "macos",
            target_os = "android",
            target_os = "ios"
        )))]
        {
            let write = self
                .0
                .update(|cx| cx.write_credentials(ITEM, ACCOUNT, secret));
            write.await
        }
    }
}

pub(crate) const NOT_A_KEY: &str = "its keychain item does not hold a Hushroom key";
pub(crate) const NO_ITEM: &str = "the keychain holds no Hushroom storage key";

/// The key the keychain holds, if it holds one. What is there is never
/// written over: it may be the only thing that opens a store.
async fn held(keychain: &impl Keychain) -> Result<Option<DeviceKey>, String> {
    match keychain.read().await.map_err(|error| error.to_string())? {
        Some(held) => DeviceKey::take_text(held)
            .map(Some)
            .ok_or_else(|| NOT_A_KEY.to_owned()),
        None => Ok(None),
    }
}

/// The device key the keychain holds, made and stored there on first use.
/// `sealed` says the folder's key is already sealed: only the key that sealed
/// it is of any use then, so none is made. The error is the reason to show
/// the person; it holds nothing secret.
async fn fetch(keychain: &impl Keychain, sealed: bool) -> Result<DeviceKey, String> {
    if let Some(key) = held(keychain).await? {
        return Ok(key);
    }
    if sealed {
        return Err(NO_ITEM.to_owned());
    }
    let _first_use = keychain
        .first_use()
        .await
        .map_err(|error| format!("the first key could not be made safely: {error}"))?;
    // Another start may have stored its key while this one waited.
    if let Some(key) = held(keychain).await? {
        return Ok(key);
    }
    let made = DeviceKey::generate();
    keychain
        .write(made.to_text().as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    // What the keychain holds now is the key, whoever wrote it: a store
    // sealed with one the keychain did not keep could never be opened again.
    let held = keychain
        .read()
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the keychain did not keep the key it was given".to_owned())?;
    DeviceKey::take_text(held).ok_or_else(|| NOT_A_KEY.to_owned())
}

/// Gets the device key for this start, before the account in `root` is
/// looked at. It waits for the person where the system asks them something.
pub async fn unlock(cx: &AsyncApp, root: &Path) {
    let switch = std::env::var(SWITCH).ok();
    let release = cfg!(any(target_os = "android", target_os = "ios"))
        || build_info::current().channel() != Channel::Development;
    let storage = hushroom_core::cordn_chat::key_storage(root);
    match plan(switch.as_deref(), release, storage) {
        Plan::Leave => {
            tracing::info!("a development build keeps master.key as a file; {SWITCH}=on seals it")
        }
        Plan::Off => device_key::install_refusal(&format!("{SWITCH} is set to off")),
        Plan::Ask => match fetch(&System(cx, root), storage == KeyStorage::Keychain).await {
            Ok(key) => {
                device_key::install(key);
                tracing::info!("the system keychain gave Hushroom its storage key");
            }
            Err(reason) => {
                tracing::warn!(reason, "the system keychain gave no storage key");
                device_key::install_refusal(&reason);
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use std::task::{Context, Poll, Waker};

    use super::*;

    #[test]
    fn a_release_asks_and_a_build_from_a_checkout_asks_only_for_a_sealed_folder() {
        use KeyStorage::{File, Keychain, None as NoKey};
        for storage in [NoKey, File, Keychain] {
            assert_eq!(plan(None, true, storage), Plan::Ask);
            assert_eq!(plan(Some("off"), true, storage), Plan::Off);
            assert_eq!(plan(Some(" on "), false, storage), Plan::Ask);
            assert_eq!(plan(Some("anything else"), true, storage), Plan::Ask);
        }
        assert_eq!(plan(None, false, NoKey), Plan::Leave);
        assert_eq!(plan(None, false, File), Plan::Leave);
        assert_eq!(plan(None, false, Keychain), Plan::Ask);
        assert_eq!(plan(Some("0"), false, Keychain), Plan::Off);
    }

    /// A keychain in memory. `replaces` writes over what it holds, as
    /// Windows and the Secret Service do; without it the first write stays,
    /// as on macOS. `loses` drops what is written, `failing` refuses to be
    /// read, and `locked_out` cannot take the first-use lock. `meanwhile` is
    /// what another start stored while this one waited for that lock.
    /// `calls` is what was asked of it, each with whether the lock was held.
    #[derive(Default)]
    struct Fake {
        held: RefCell<Option<Vec<u8>>>,
        writes: Cell<usize>,
        replaces: bool,
        loses: bool,
        failing: bool,
        locked_out: bool,
        meanwhile: RefCell<Option<Vec<u8>>>,
        locked: Rc<Cell<bool>>,
        calls: RefCell<Vec<(&'static str, bool)>>,
    }

    /// The fake's first-use lock, held until it drops.
    struct Guard(Rc<Cell<bool>>);

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.set(false);
        }
    }

    impl Fake {
        fn called(&self, what: &'static str) {
            self.calls.borrow_mut().push((what, self.locked.get()));
        }
    }

    impl Keychain for Fake {
        type FirstUse = Guard;

        async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
            self.called("read");
            if self.failing {
                anyhow::bail!("Keychain access was cancelled.");
            }
            Ok(self.held.borrow().clone())
        }

        async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
            self.called("write");
            self.writes.set(self.writes.get() + 1);
            if !self.loses && (self.replaces || self.held.borrow().is_none()) {
                *self.held.borrow_mut() = Some(secret.to_vec());
            }
            Ok(())
        }

        async fn first_use(&self) -> anyhow::Result<Guard> {
            if self.locked_out {
                anyhow::bail!("Permission denied");
            }
            if let Some(theirs) = self.meanwhile.borrow_mut().take() {
                *self.held.borrow_mut() = Some(theirs);
            }
            self.locked.set(true);
            Ok(Guard(self.locked.clone()))
        }
    }

    /// The value of a future that has nothing to wait for.
    fn now<T>(future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("a fake keychain never waits"),
        }
    }

    /// A start with a folder whose key is not sealed yet.
    fn fetched(keychain: &Fake) -> Result<DeviceKey, String> {
        now(fetch(keychain, false))
    }

    #[test]
    fn the_first_start_makes_a_key_and_later_starts_get_the_same_one() {
        for replaces in [false, true] {
            let keychain = Fake {
                replaces,
                ..Fake::default()
            };
            let first = fetched(&keychain).unwrap();
            assert_eq!(keychain.writes.get(), 1);
            // The look again, the write and the read back are all one turn
            // under the lock, which is let go at the end.
            assert_eq!(
                *keychain.calls.borrow(),
                [
                    ("read", false),
                    ("read", true),
                    ("write", true),
                    ("read", true)
                ]
            );
            assert!(!keychain.locked.get());
            let stored = keychain.held.borrow().clone().unwrap();
            assert_eq!(stored, first.to_text().as_bytes());
            assert!(fetched(&keychain).unwrap() == first);
            assert!(now(fetch(&keychain, true)).unwrap() == first);
            assert_eq!(keychain.writes.get(), 1, "a held key is never written over");
        }
    }

    #[test]
    fn two_starts_that_both_find_no_key_end_with_the_same_one() {
        // Both found nothing. The other start had the lock first and stored
        // its key, in a keychain where a second write would replace it.
        let theirs = DeviceKey::generate();
        let keychain = Fake {
            replaces: true,
            meanwhile: RefCell::new(Some(theirs.to_text().as_bytes().to_vec())),
            ..Fake::default()
        };
        let ours = fetched(&keychain).unwrap();
        assert!(ours == theirs);
        assert_eq!(keychain.writes.get(), 0, "their key is not written over");
        let stored = keychain.held.borrow().clone().unwrap();
        assert_eq!(stored, theirs.to_text().as_bytes());
    }

    #[test]
    fn the_key_another_start_stored_first_is_the_one_used() {
        // A start that does not share the lock stored its key between this
        // one's look and its write, in a keychain that keeps the first.
        struct Raced(Fake, DeviceKey);
        impl Keychain for Raced {
            type FirstUse = ();
            async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
                self.0.read().await
            }
            async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
                self.0.write(self.1.to_text().as_bytes()).await?;
                self.0.write(secret).await
            }
            async fn first_use(&self) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let theirs = DeviceKey::generate();
        let keychain = Raced(Fake::default(), theirs.clone());
        let ours = now(fetch(&keychain, false)).unwrap();
        assert!(ours == theirs);
    }

    #[test]
    fn no_key_is_made_for_a_folder_that_is_already_sealed() {
        let emptied = Fake {
            replaces: true,
            ..Fake::default()
        };
        assert_eq!(now(fetch(&emptied, true)).unwrap_err(), NO_ITEM);
        assert_eq!(emptied.writes.get(), 0);
        assert!(emptied.held.borrow().is_none());
    }

    #[test]
    fn of_several_stored_keys_every_start_takes_the_first() {
        use std::time::Duration;
        assert_eq!(first_stored(Vec::new()), None);
        let (early, late) = (Duration::from_secs(10), Duration::from_secs(11));
        let stored = vec![(late, b"second".to_vec()), (early, b"first".to_vec())];
        assert_eq!(first_stored(stored.clone()).as_deref(), Some(&b"first"[..]));
        // In whatever order the keyring lists them.
        let listed_the_other_way = stored.into_iter().rev().collect();
        assert_eq!(
            first_stored(listed_the_other_way).as_deref(),
            Some(&b"first"[..])
        );
        // Stored in the same second: the bytes decide, the same for all.
        let tied = vec![(early, b"b".to_vec()), (early, b"a".to_vec())];
        assert_eq!(first_stored(tied.clone()).as_deref(), Some(&b"a"[..]));
        assert_eq!(
            first_stored(tied.into_iter().rev().collect()).as_deref(),
            Some(&b"a"[..])
        );
    }

    #[test]
    fn the_lock_file_keeps_a_second_start_out_until_the_first_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keychain.lock");
        let first = lock_file(&path).unwrap();
        // Another start is another open file, in this process as in any.
        let second = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(second.try_lock().is_err(), "the first start holds it");
        drop(first);
        second
            .try_lock()
            .expect("free once the first start is done");
    }

    #[test]
    fn no_key_is_made_without_the_first_use_lock() {
        let keychain = Fake {
            locked_out: true,
            replaces: true,
            ..Fake::default()
        };
        let reason = fetched(&keychain).unwrap_err();
        assert!(reason.contains("Permission denied"), "{reason}");
        assert_eq!(keychain.writes.get(), 0);
    }

    #[test]
    fn a_keychain_that_refuses_or_holds_something_else_gives_no_key() {
        let refusing = Fake {
            failing: true,
            ..Fake::default()
        };
        assert_eq!(
            fetched(&refusing).unwrap_err(),
            "Keychain access was cancelled."
        );
        assert_eq!(refusing.writes.get(), 0);

        let foreign = Fake {
            replaces: true,
            ..Fake::default()
        };
        *foreign.held.borrow_mut() = Some(b"not a key".to_vec());
        assert_eq!(fetched(&foreign).unwrap_err(), NOT_A_KEY);
        assert_eq!(foreign.writes.get(), 0, "what is there is left alone");
        assert_eq!(foreign.held.borrow().as_deref(), Some(&b"not a key"[..]));

        let forgetful = Fake {
            loses: true,
            ..Fake::default()
        };
        assert!(fetched(&forgetful).unwrap_err().contains("did not keep"));
    }
}
