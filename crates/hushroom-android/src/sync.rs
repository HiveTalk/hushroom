//! Headless sync entry points for Android's background worker (and later its
//! push service): `HushroomSyncWorker` calls `nativeSyncOnce`, which runs one
//! bounded [`hushroom_core::sync_pass`] and posts the notifications it
//! produces. Coordinates through [`SYNC_LOCK`] and [`SYNC_CANCEL`] so the
//! foreground UI and background sync never open the account's SQLite database
//! or MLS ratchets concurrently.

#[cfg(target_os = "android")]
mod imp {
    use std::{
        fs::{self, File, OpenOptions},
        path::{Path, PathBuf},
        sync::{
            Mutex, OnceLock,
            atomic::{AtomicBool, Ordering},
        },
    };

    use gpui_mobile::android::jni as jni_helpers;
    use jni::objects::{JClass, JObject, JString};
    use tokio::sync::Notify;

    /// Set by `android_main` before the GPUI app opens any account state.
    static UI_RUNNING: AtomicBool = AtomicBool::new(false);
    /// Serializes background sync passes against each other and against UI startup.
    static SYNC_LOCK: Mutex<()> = Mutex::new(());
    static SYNC_CANCEL: OnceLock<Notify> = OnceLock::new();

    fn sync_cancel() -> &'static Notify {
        SYNC_CANCEL.get_or_init(Notify::new)
    }

    fn lock_store_file(root: &Path) -> std::io::Result<File> {
        fs::create_dir_all(root)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("sync.lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn try_lock_store_file(root: &Path) -> Option<File> {
        fs::create_dir_all(root).ok()?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("sync.lock"))
            .ok()?;
        file.try_lock().ok()?;
        Some(file)
    }

    /// Cancels any in-flight background sync pass, waits for it to park its
    /// backend and release the store, and claims the cross-process `sync.lock`
    /// for the lifetime of the foreground UI.
    pub fn claim_for_ui(root: &Path) -> Option<File> {
        UI_RUNNING.store(true, Ordering::Release);
        sync_cancel().notify_waiters();
        let _in_proc = SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        lock_store_file(root).ok()
    }

    /// Error type for the JNI entry's `EnvUnowned::with_env`: the policy
    /// bound wants `std::error::Error`, and helpers report `String`s.
    #[derive(Debug)]
    struct EntryError(String);

    impl std::fmt::Display for EntryError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for EntryError {}

    impl From<jni::errors::Error> for EntryError {
        fn from(err: jni::errors::Error) -> Self {
            Self(err.to_string())
        }
    }

    impl From<String> for EntryError {
        fn from(err: String) -> Self {
            Self(err)
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_hivetalk_hushroom_HushroomSync_nativeSyncOnce<'caller>(
        mut unowned_env: jni::EnvUnowned<'caller>,
        _class: JClass<'caller>,
        context: JObject<'caller>,
        data_dir: JString<'caller>,
    ) {
        if UI_RUNNING.load(Ordering::Acquire) {
            return;
        }
        let root = unowned_env
            .with_env(|env| -> Result<PathBuf, EntryError> {
                crate::context::set_app_context(env, &context)?;
                Ok(PathBuf::from(jni_helpers::get_string(env, &data_dir)))
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
        if root.as_os_str().is_empty() {
            return;
        }
        let Ok(_in_proc) = SYNC_LOCK.try_lock() else {
            log::debug!("background sync skipped: another pass or UI transition holds SYNC_LOCK");
            return;
        };
        if UI_RUNNING.load(Ordering::Acquire) {
            log::debug!("background sync skipped: the app is running");
            return;
        }
        let Some(_file_lock) = try_lock_store_file(&root) else {
            log::debug!("background sync skipped: sync.lock is held");
            return;
        };
        crate::init_android_logger();
        crate::android_app::install_platform_hooks();
        gpui_mobile::android::jni::install_panic_hook();
        let _ = hushroom_core::init_tls();
        log::debug!("background sync pass starting");
        match hushroom::sync::run_pass_until(root, &UI_RUNNING, sync_cancel()) {
            Some(report) => log::debug!(
                "background sync pass done: connected={} events={} alerts={} ended={}",
                report.connected,
                report.events,
                report.alerts,
                report.ended
            ),
            None => log::debug!("background sync pass: no account to restore"),
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::claim_for_ui;
