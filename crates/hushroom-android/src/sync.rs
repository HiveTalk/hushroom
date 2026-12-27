//! Headless sync entry points for Android's background worker (and later its
//! push service): `HushroomSyncWorker` calls `nativeSyncOnce`, which runs one
//! bounded [`hushroom_core::sync_pass`] and posts the notifications it
//! produces. With the app running the pass is skipped — its own session is
//! already syncing.

#[cfg(target_os = "android")]
mod imp {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
    };

    use gpui_mobile::android::jni as jni_helpers;
    use jni::objects::{JClass, JObject, JString};

    /// Set by `android_main` while the GPUI app owns the process.
    static UI_RUNNING: AtomicBool = AtomicBool::new(false);

    pub fn mark_ui_running() {
        UI_RUNNING.store(true, Ordering::Release);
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
        let root = unowned_env
            .with_env(|env| -> Result<PathBuf, EntryError> {
                crate::context::set_app_context(env, &context)?;
                // Gives `with_env`/`java_vm` a VM for this process and a context
                // jobject for helpers that ask `jni_helpers::activity`.
                jni_helpers::set_host_activity(env, &context)?;
                Ok(PathBuf::from(jni_helpers::get_string(env, &data_dir)))
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
        if root.as_os_str().is_empty() {
            return;
        }
        if UI_RUNNING.load(Ordering::Acquire) {
            log::info!("background sync skipped: the app is running");
            return;
        }
        // The pass posts notifications and reads the sealed account key
        // through the platform hooks; install them if the app never did.
        crate::android_app::install_platform_hooks();
        // The app path initializes this in `android_main`; a worker-started
        // process never runs it, and without a logger every `log` call is
        // dropped.
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("Hushroom"),
        );
        gpui_mobile::android::jni::install_panic_hook();
        let _ = hushroom_core::init_tls();
        log::info!("background sync pass starting (data_dir={})", root.display());
        match hushroom::sync::run_pass(root) {
            Some(report) => log::info!(
                "background sync pass done: connected={} events={} alerts={} ended={}",
                report.connected, report.events, report.alerts, report.ended
            ),
            None => log::info!("background sync pass: no account to restore"),
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::mark_ui_running;
