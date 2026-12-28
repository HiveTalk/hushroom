//! One bounded background sync pass, for Android's worker and push paths:
//! restores the startup account, streams events through the same
//! [`Application`] the window drives, and posts each notification through the
//! platform hook. Runs with no window and no GPUI.

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

use hushroom_core::{
    chat,
    runtime::BackgroundRuntime,
    sync_pass::{self, SyncPassOptions, SyncPassReport},
};
use tokio::sync::Notify;

#[cfg(feature = "cordn")]
use crate::keychain;
use crate::{platform_hooks, ui::layout_prefs::Layout};

/// Gets the device key for this process, as `keychain::unlock` does for the
/// windowed app but without GPUI: the platform keystore is read through the
/// hooks and the answer installed for every store the pass opens. A sealed
/// store with no key records why it cannot open, exactly as the app would.
#[cfg(feature = "cordn")]
fn unlock_device_key(root: &std::path::Path) {
    use hushroom_core::cordn::device_key::{self, DeviceKey, KeyStorage};

    let storage = hushroom_core::cordn_chat::key_storage(root);
    match platform_hooks::read_keystore() {
        Ok(Some(secret)) => match DeviceKey::take_text(secret) {
            Some(key) => {
                device_key::install(key);
                log::info!("background sync: the platform keystore gave the storage key");
            }
            None => device_key::install_refusal(keychain::NOT_A_KEY),
        },
        Ok(None) => {
            if storage == KeyStorage::Keychain {
                device_key::install_refusal(keychain::NO_ITEM);
            }
        }
        Err(reason) => device_key::install_refusal(&reason.to_string()),
    }
}

#[cfg(not(feature = "cordn"))]
fn unlock_device_key(_: &std::path::Path) {}

/// Runs one pass against the account saved under `root`, posting
/// notifications as the person's settings say. `None` when no account is
/// saved to restore.
pub fn run_pass(root: PathBuf) -> Option<SyncPassReport> {
    let cancel_flag = AtomicBool::new(false);
    let cancel_wake = Notify::new();
    run_pass_until(root, &cancel_flag, &cancel_wake)
}

/// As [`run_pass`], stopping immediately when `cancel_flag` is set and
/// `cancel_wake` notifies so a starting UI never shares the account store.
pub fn run_pass_until(
    root: PathBuf,
    cancel_flag: &AtomicBool,
    cancel_wake: &Notify,
) -> Option<SyncPassReport> {
    let layout = Layout::read(&root);
    let notify_enabled = layout.notifications.unwrap_or(true);
    let show_text = layout.notification_text.unwrap_or(true);
    unlock_device_key(&root);
    let runtime = Arc::new(BackgroundRuntime::new().ok()?);
    let pass_runtime = runtime.clone();
    runtime.block_on(async move {
        sync_pass::run_until(
            pass_runtime,
            root,
            move |alert: chat::Alert| {
                if !notify_enabled {
                    return;
                }
                let body = alert.display_body(show_text);
                platform_hooks::show_notification(&alert.title, &body, Some(alert.room.as_str()));
            },
            SyncPassOptions::default(),
            cancel_flag,
            cancel_wake,
        )
        .await
    })
}
