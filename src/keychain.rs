//! Asks the system keychain for Hushroom's device key before anything opens
//! the saved account.
//!
//! The account's store keeps its `master.key` sealed under that key (see
//! `hushroom_cordn::device_key`), so a copy of the data folder alone opens
//! nothing. The keychain is the macOS login keychain, Windows Credential
//! Manager, or the Secret Service on Linux, through GPUI's own credential
//! calls. One item serves every data folder of this user on this device.
//! GPUI names it its own way outside macOS: the Secret Service item carries
//! Zed's label ("zed-github-account") with `ITEM` as its `url` attribute, and
//! the Windows credential is called "zed:url=" followed by `ITEM`.
//!
//! Where the keychain gives no key, a store that was never sealed goes on as
//! a plain file, and one that was sealed says why it cannot be opened: no
//! path here makes a new key over a sealed store, and none writes where a
//! read found a key.
//!
//! Windows and the Secret Service replace an item that is written twice, so
//! two starts that both found no key could each store their own and leave one
//! of them with a store sealed under a key nothing holds any more. The first
//! key is therefore made under a lock every start of this user shares.

use std::path::{Path, PathBuf};

use gpui::AsyncApp;
use hushroom_core::cordn::device_key::{self, DeviceKey, KeyStorage};

use crate::build_info::{self, Channel};

/// The keychain item's name: what macOS shows when it asks, and what the
/// item is listed under in Keychain Access. Windows and the Secret Service
/// list it as the module comment says.
const ITEM: &str = "Hushroom storage key";
const ACCOUNT: &str = "Hushroom";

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
    /// Stores `secret` where there was none. On macOS an item written by
    /// another start of Hushroom in the meantime stays; elsewhere this
    /// replaces it, which is why it is only called under `first_use`.
    async fn write(&self, secret: &[u8]) -> anyhow::Result<()>;
    /// Waits until no other start of Hushroom for this user is making the
    /// first key.
    async fn first_use(&self) -> anyhow::Result<Self::FirstUse>;
}

struct System<'a>(&'a AsyncApp);

/// The lock's file: beside the default data folder whichever folder this
/// start uses, because the keychain item is one per user.
fn first_use_lock() -> anyhow::Result<PathBuf> {
    let folder = hushroom_core::user_directory()
        .ok_or_else(|| anyhow::anyhow!("there is no application data directory"))?;
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join("keychain.lock"))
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
        let locked = self
            .0
            .background_executor()
            .spawn(async { anyhow::Ok(lock_file(&first_use_lock()?)?) })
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

    async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let read = self.0.update(|cx| cx.read_credentials(ITEM));
        Ok(read.await?.map(|(_, secret)| secret))
    }

    async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
        #[cfg(target_os = "macos")]
        {
            let write = self
                .0
                .update(|cx| cx.write_credentials_if_not_exists(ITEM, ACCOUNT, secret));
            write.await.map(|_| ())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let write = self
                .0
                .update(|cx| cx.write_credentials(ITEM, ACCOUNT, secret));
            write.await
        }
    }
}

const NOT_A_KEY: &str = "its keychain item does not hold a Hushroom key";
const NO_ITEM: &str = "the keychain holds no Hushroom storage key";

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
    let release = build_info::current().channel() != Channel::Development;
    let storage = hushroom_core::cordn_chat::key_storage(root);
    match plan(switch.as_deref(), release, storage) {
        Plan::Leave => {
            tracing::info!("a development build keeps master.key as a file; {SWITCH}=on seals it")
        }
        Plan::Off => device_key::install_refusal(&format!("{SWITCH} is set to off")),
        Plan::Ask => match fetch(&System(cx), storage == KeyStorage::Keychain).await {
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
