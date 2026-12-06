//! Asks the system keychain for Hushroom's device key before anything opens
//! the saved account.
//!
//! The account's store keeps its `master.key` sealed under that key (see
//! `hushroom_cordn::device_key`), so a copy of the data folder alone opens
//! nothing. The keychain is the macOS login keychain, Windows Credential
//! Manager, or the Secret Service on Linux, through GPUI's own credential
//! calls. One item serves every data folder of this user on this device.
//!
//! Where the keychain gives no key, a store that was never sealed goes on as
//! a plain file, and one that was sealed says why it cannot be opened: no
//! path here makes a new key over a sealed store.

use std::path::Path;

use gpui::AsyncApp;
use hushroom_core::cordn::device_key::{self, DeviceKey, KeyStorage};

use crate::build_info::{self, Channel};

/// The keychain item's name: what macOS shows when it asks, and what the
/// item is listed under in the system's own keychain viewer.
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
    async fn read(&self) -> anyhow::Result<Option<Vec<u8>>>;
    /// Stores `secret` where there was none. An item written by another
    /// start of Hushroom in the meantime may stay instead.
    async fn write(&self, secret: &[u8]) -> anyhow::Result<()>;
}

struct System<'a>(&'a AsyncApp);

impl Keychain for System<'_> {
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

/// The device key the keychain holds, made and stored there on first use.
/// The error is the reason to show the person; it holds nothing secret.
async fn fetch(keychain: &impl Keychain) -> Result<DeviceKey, String> {
    if let Some(held) = keychain.read().await.map_err(|error| error.to_string())? {
        // Never written over: it may be the only thing that opens a store.
        return DeviceKey::take_text(held).ok_or_else(|| NOT_A_KEY.to_owned());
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
        Plan::Ask => match fetch(&System(cx)).await {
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

    /// A keychain in memory. `loses` drops what is written, and `failing`
    /// refuses to be read.
    #[derive(Default)]
    struct Fake {
        held: RefCell<Option<Vec<u8>>>,
        writes: Cell<usize>,
        loses: bool,
        failing: bool,
    }

    impl Keychain for Fake {
        async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
            if self.failing {
                anyhow::bail!("Keychain access was cancelled.");
            }
            Ok(self.held.borrow().clone())
        }

        async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
            self.writes.set(self.writes.get() + 1);
            if !self.loses && self.held.borrow().is_none() {
                *self.held.borrow_mut() = Some(secret.to_vec());
            }
            Ok(())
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

    fn fetched(keychain: &Fake) -> Result<DeviceKey, String> {
        now(fetch(keychain))
    }

    #[test]
    fn the_first_start_makes_a_key_and_later_starts_get_the_same_one() {
        let keychain = Fake::default();
        let first = fetched(&keychain).unwrap();
        assert_eq!(keychain.writes.get(), 1);
        let stored = keychain.held.borrow().clone().unwrap();
        assert_eq!(stored, first.to_text().as_bytes());
        assert!(fetched(&keychain).unwrap() == first);
        assert_eq!(keychain.writes.get(), 1, "a held key is never written over");
    }

    #[test]
    fn the_key_another_start_stored_first_is_the_one_used() {
        // Both starts found nothing; the other one's write landed first.
        struct Raced(Fake, DeviceKey);
        impl Keychain for Raced {
            async fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
                self.0.read().await
            }
            async fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
                self.0.write(self.1.to_text().as_bytes()).await?;
                self.0.write(secret).await
            }
        }
        let theirs = DeviceKey::generate();
        let keychain = Raced(Fake::default(), theirs.clone());
        let ours = now(fetch(&keychain)).unwrap();
        assert!(ours == theirs);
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

        let foreign = Fake::default();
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
