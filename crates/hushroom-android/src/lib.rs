//! Android entry point (`ANativeActivity_onCreate`) booting the real Hushroom
//! GPUI + Anthos UI on `gpui-mobile` with Android Keystore, notifications,
//! URL intents, deep links, and optional LiveKit Rust WebRTC voice/video.

#[cfg(target_os = "android")]
extern crate gpui_mobile;

#[cfg(target_os = "android")]
mod call_audio;

#[cfg(target_os = "android")]
mod context;

#[cfg(target_os = "android")]
mod keystore;

#[cfg(target_os = "android")]
mod room_tap;

#[cfg(target_os = "android")]
mod sync;

#[cfg(all(target_os = "android", feature = "voice"))]
mod camera;

/// Initializes `android_logger` restricted to Hushroom's own crates so third-party
/// dependencies (`gpui_mobile`, `livekit`, `reqwest`, `tungstenite`) never leak
/// deep-link URLs, tokens, room names, or typed text into `logcat`. Honors
/// `HUSHROOM_LOG` (`YAPFAST_LOG` fallback) for Hushroom targets only.
#[cfg(target_os = "android")]
pub(crate) fn init_android_logger() {
    let level = match std::env::var("HUSHROOM_LOG")
        .or_else(|_| std::env::var("YAPFAST_LOG"))
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some("trace") => "trace",
        Some("debug") => "debug",
        Some("info") => "info",
        Some("warn") => "warn",
        Some("error") => "error",
        Some("off") => "off",
        _ if cfg!(debug_assertions) => "info",
        _ => "warn",
    };
    let spec = format!(
        "off,hushroom={level},hushroom_core={level},hushroom_cordn={level},hushroom_android={level}"
    );
    let filter = android_logger::FilterBuilder::new().parse(&spec).build();
    let max_level = filter.filter();
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(max_level)
            .with_filter(filter)
            .with_tag("Hushroom"),
    );
}

#[cfg(target_os = "android")]
mod android_app {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicI32, Ordering},
    };

    use android_activity::AndroidApp;
    use gpui_mobile::packages::{deeplink, notifications, url_launcher};
    use hushroom::platform_hooks::{self, PlatformHooks};
    use hushroom_core::runtime::BackgroundRuntime;

    use crate::{call_audio, keystore};

    static NEXT_NOTIFICATION_ID: AtomicI32 = AtomicI32::new(1000);

    fn android_data_dir(app: &AndroidApp) -> anyhow::Result<PathBuf> {
        // Fail closed if Android provides no app-private internal storage path:
        // never fall back to shared/world-readable directories like /data/local/tmp.
        let base = app.internal_data_path().ok_or_else(|| {
            anyhow::anyhow!("Android internal_data_path unavailable; refusing to open store")
        })?;
        let dir = base.join("hushroom");
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[cfg(feature = "voice")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn JNI_OnLoad(
        vm: *mut std::ffi::c_void,
        _reserved: *mut std::ffi::c_void,
    ) -> i32 {
        unsafe {
            hushroom_core::init_android_webrtc_jvm(vm);
        }
        0x0001_0006
    }

    fn init_livekit_webrtc() {
        #[cfg(feature = "voice")]
        {
            if keystore::init_webrtc_context() {
                log::debug!("LiveKit Android WebRTC JVM + ContextUtils initialized");
            } else {
                log::warn!(
                    "LiveKit Android WebRTC JVM initialized (ContextUtils missing libwebrtc.jar?)"
                );
            }
            crate::camera::install_driver();
        }
        hushroom_core::install_mic_permission_hook(Box::new(call_audio::ensure_mic_permission));
    }

    /// The platform hooks, shared by the app start and the headless sync
    /// pass: each resolves an Activity when one is attached and the stored
    /// application context otherwise, so whichever installs first serves
    /// both.
    pub(crate) fn platform_hooks_value() -> PlatformHooks {
        PlatformHooks {
            open_url: Box::new(|url| {
                url_launcher::launch_url(url)
                    .map(|_| ())
                    .map_err(|err| anyhow::anyhow!("{err}"))
            }),
            show_notification: Box::new(|title, body, room_id| {
                let id = NEXT_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
                // HushroomNotify works with any context and is the only path
                // that sets a content intent, so a tap can name its room.
                let _ = crate::context::with_env(|env| {
                    crate::context::notify(env, id, title, body, room_id)
                });
            }),
            read_keystore: Box::new(keystore::read_secret),
            write_keystore: Box::new(keystore::write_secret),
            move_task_to_back: Box::new(keystore::move_task_to_back),
            call_audio_set: Box::new(|in_call, camera| call_audio::set_active(in_call, camera)),
            call_audio_speakerphone: Box::new(call_audio::set_speakerphone),
            call_audio_speakerphone_on: Box::new(call_audio::speakerphone_on),
        }
    }

    /// Installs only the platform hooks — what a headless sync pass needs,
    /// with none of the Activity-bound setup.
    pub(crate) fn install_platform_hooks() {
        platform_hooks::install(platform_hooks_value());
    }

    fn install_android_hooks() {
        if let Err(err) = notifications::initialize() {
            log::warn!("Android local notifications init failed: {err}");
        }
        // Warm deep links land here while the app runs; the store drains the
        // queue once the signed-in UI can act on them.
        deeplink::set_deep_link_handler(|url| {
            platform_hooks::push_pending_link(url);
        });
        keystore::install_ime_inset_watcher();
        install_platform_hooks();
    }

    #[unsafe(no_mangle)]
    fn android_main(app: AndroidApp) {
        crate::init_android_logger();
        gpui_mobile::android::jni::install_panic_hook();

        let _ = hushroom_core::init_tls();
        let data_dir = match android_data_dir(&app) {
            Ok(dir) => dir,
            Err(err) => {
                log::error!("Hushroom Android cannot start: {err}");
                return;
            }
        };
        log::debug!("Hushroom Android starting");

        let _platform = gpui_mobile::android::jni::init_platform(&app);
        let Some(shared) = gpui_mobile::android::jni::shared_platform() else {
            log::error!("gpui_mobile::android::jni::shared_platform() returned None");
            return;
        };

        init_livekit_webrtc();
        install_android_hooks();
        // Cancel any in-flight background sync pass and hold exclusive store
        // ownership before opening the account's SQLite database / MLS state.
        let _sync_lock = crate::sync::claim_for_ui(&data_dir);

        let initial_link = deeplink::get_initial_link().ok().flatten();
        let runtime = match BackgroundRuntime::new() {
            Ok(rt) => rt,
            Err(err) => {
                log::error!("BackgroundRuntime::new failed: {err}");
                return;
            }
        };

        if let Err(err) = hushroom::run_android(shared.into_rc(), runtime, data_dir, initial_link) {
            log::error!("hushroom::run_android exited with error: {err:#}");
        }
        // NativeActivity spawns a fresh thread if Android recreates the Activity
        // in the same process, where GPUI's main-thread-pinned App cannot be
        // re-initialized. Exit cleanly on Destroy so the next launch starts fresh.
        std::process::exit(0);
    }
}
