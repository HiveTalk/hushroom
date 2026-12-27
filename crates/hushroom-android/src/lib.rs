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
mod sync;

#[cfg(all(target_os = "android", feature = "voice"))]
mod camera;

#[cfg(target_os = "android")]
mod android_app {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicI32, Ordering},
    };

    use android_activity::AndroidApp;
    use gpui_mobile::{
        android::jni as jni_helpers,
        packages::{
            deeplink,
            notifications::{self, Importance, Notification, NotificationChannel},
            url_launcher,
        },
    };
    use hushroom::platform_hooks::{self, PlatformHooks};
    use hushroom_core::runtime::BackgroundRuntime;

    use crate::{call_audio, keystore};

    static NEXT_NOTIFICATION_ID: AtomicI32 = AtomicI32::new(1000);

    fn android_data_dir(app: &AndroidApp) -> PathBuf {
        let base = app
            .internal_data_path()
            .unwrap_or_else(|| PathBuf::from("/data/local/tmp/hushroom"));
        let dir = base.join("hushroom");
        let _ = std::fs::create_dir_all(&dir);
        dir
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
                log::info!("LiveKit Android WebRTC JVM + ContextUtils initialized");
            } else {
                log::warn!(
                    "LiveKit Android WebRTC JVM initialized (ContextUtils missing libwebrtc.jar?)"
                );
            }
            crate::camera::install_driver();
        }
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
                if jni_helpers::activity_as_ptr().is_null() {
                    // No Activity (a background sync pass): the context-based
                    // helper still posts.
                    let _ = jni_helpers::with_env(|env| {
                        crate::context::notify_headless(env, id, title, body, room_id)
                    });
                    return;
                }
                let notification = Notification {
                    id,
                    title: title.to_owned(),
                    body: body.to_owned(),
                    channel: NotificationChannel {
                        id: "hushroom_messages".into(),
                        name: "Messages".into(),
                        description: "Hushroom messages and calls".into(),
                        importance: Importance::High,
                    },
                    payload: room_id.map(str::to_owned),
                };
                if let Err(err) = notifications::show(&notification) {
                    log::warn!("Android local notification failed: {err}");
                }
            }),
            read_keystore: Box::new(keystore::read_secret),
            write_keystore: Box::new(keystore::write_secret),
            move_task_to_back: Box::new(keystore::move_task_to_back),
            call_audio_set: Box::new(|in_call, camera| {
                call_audio::set_active(in_call, camera)
            }),
            call_audio_speakerphone: Box::new(|on| call_audio::set_speakerphone(on)),
            call_audio_speakerphone_on: Box::new(|| call_audio::speakerphone_on()),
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
        keystore::install_ime_inset_watcher();
        install_platform_hooks();
    }

    #[unsafe(no_mangle)]
    fn android_main(app: AndroidApp) {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("Hushroom"),
        );
        gpui_mobile::android::jni::install_panic_hook();

        let _ = hushroom_core::init_tls();
        let data_dir = android_data_dir(&app);
        log::info!("Hushroom Android starting (data_dir={})", data_dir.display());

        let _platform = gpui_mobile::android::jni::init_platform(&app);
        let Some(shared) = gpui_mobile::android::jni::shared_platform() else {
            log::error!("gpui_mobile::android::jni::shared_platform() returned None");
            return;
        };

        init_livekit_webrtc();
        install_android_hooks();
        crate::sync::mark_ui_running();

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
