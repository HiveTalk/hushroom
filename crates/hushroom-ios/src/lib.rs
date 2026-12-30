//! iOS entry point booting the real Hushroom GPUI + Anthos UI on
//! `gpui-mobile` with the iOS Keychain, notifications, deep links, and URL
//! opening.
//!
//! Unlike Android, Hushroom does not own the gpui `Application` on iOS:
//! gpui-mobile's FFI layer builds it inside the Swift-hosted process and
//! invokes the callback registered here. The Swift shell calls
//! `hushroom_ios_register_app()` early in launch, then gpui-mobile's
//! `gpui_ios_run_demo()`; the callback below resolves the data directory,
//! installs the platform hooks and runs the same boot every other platform
//! runs through `hushroom::boot_app_mobile`.

#[cfg(target_os = "ios")]
extern crate gpui_mobile;

#[cfg(target_os = "ios")]
mod context;

#[cfg(target_os = "ios")]
mod keychain;

#[cfg(target_os = "ios")]
mod mic;

#[cfg(target_os = "ios")]
mod ios_app {
    use std::sync::atomic::{AtomicI32, Ordering};

    use gpui_mobile::packages::{deeplink, notifications, url_launcher};
    use hushroom::platform_hooks::{self, PlatformHooks};
    use hushroom_core::runtime::BackgroundRuntime;

    use crate::{context, keychain, mic};

    static NEXT_NOTIFICATION_ID: AtomicI32 = AtomicI32::new(1000);

    /// Minimal logger routing Rust `log` records through NSLog so they land
    /// in the unified system log, visible in Console.app and
    /// `xcrun simctl spawn ... log stream`. Restricted by target prefix
    /// inside the format path rather than the log filter — the `log` crate
    /// filters per-crate statically and Hushroom targets are the only ones
    /// that may carry anything sensitive anyway, but dependency chatter
    /// (deep-link URLs, tokens) must never reach the system log.
    struct NsLogLogger;

    impl log::Log for NsLogLogger {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            let target = metadata.target();
            target.starts_with("hushroom") || target == "libwebrtc"
        }

        fn log(&self, record: &log::Record) {
            if self.enabled(record.metadata()) {
                nslog(&format!(
                    "[{}] {}: {}",
                    record.level(),
                    record.target(),
                    record.args()
                ));
            }
        }

        fn flush(&self) {}
    }

    fn nslog(msg: &str) {
        // stderr reaches the iOS unified log (and idevicesyslog) as plain
        // process output. The os_log() C entry points are statement-expression
        // macros over a clang builtin, so they cannot be called from Rust;
        // _os_log_impl wants a pre-encoded format buffer we cannot build.
        eprintln!("{msg}");
        // NSLog too: it links (unlike os_log) and may survive where stderr
        // does not, e.g. when the app is not attached to a debugger.
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        unsafe {
            unsafe extern "C" {
                fn NSLog(fmt: *mut AnyObject, ...);
            }
            // The message goes in as the FORMAT string: unified-log redacts
            // dynamic string arguments as <private>, while format text stays
            // public. '%' must be doubled so it cannot read as a specifier.
            let escaped = msg.replace('%', "%%");
            let c_msg = std::ffi::CString::new(escaped).unwrap_or_default();
            let ns_msg: *mut AnyObject = msg_send![class!(NSString), alloc];
            let ns_msg: *mut AnyObject =
                msg_send![ns_msg, initWithUTF8String: c_msg.as_ptr()];
            NSLog(ns_msg);
        }
    }

    /// The platform hooks, mirroring the Android crate's
    /// `platform_hooks_value`. What iOS cannot do gets a faithful no-op:
    /// `move_task_to_back` (apps cannot background themselves on iOS) and
    /// the call-audio routing trio (voice is not part of the first iOS
    /// build; when it lands, routing belongs to the LiveKit/WebRTC audio
    /// session configuration, not to a hook here).
    fn platform_hooks_value() -> PlatformHooks {
        PlatformHooks {
            open_url: Box::new(|url| {
                url_launcher::launch_url(url)
                    .map(|_| ())
                    .map_err(|err| anyhow::anyhow!("{err}"))
            }),
            show_notification: Box::new(|title, body, room_id| {
                let id = NEXT_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
                let notification = notifications::Notification {
                    id,
                    title: title.to_owned(),
                    body: body.to_owned(),
                    channel: notifications::NotificationChannel::default(),
                    payload: room_id.map(str::to_owned),
                };
                if let Err(err) = notifications::show(&notification) {
                    log::warn!("iOS local notification failed: {err}");
                }
            }),
            read_keystore: Box::new(keychain::read_secret),
            write_keystore: Box::new(keychain::write_secret),
            move_task_to_back: Box::new(|| {}),
            call_audio_set: Box::new(|_in_call, _camera| {}),
            call_audio_speakerphone: Box::new(|_on| false),
            call_audio_speakerphone_on: Box::new(|| false),
        }
    }

    fn install_ios_hooks() {
        hushroom_core::install_mic_permission_hook(Box::new(mic::ensure_mic_permission));
        if let Err(err) = notifications::initialize() {
            log::warn!("iOS local notifications init failed: {err}");
        }
        deeplink::set_deep_link_handler(|url| {
            platform_hooks::push_pending_link(url);
        });
        platform_hooks::install(platform_hooks_value());
    }

    /// Called from the Swift shell before gpui-mobile's run entry point.
    /// Registers logging, the panic hook, and the boot callback gpui-mobile
    /// invokes once its `Application` exists.
    #[unsafe(no_mangle)]
    pub extern "C" fn hushroom_ios_register_app() {
        let level = if cfg!(debug_assertions) {
            log::LevelFilter::Info
        } else {
            // TEMP(iOS-audio-debug): Debug so the libwebrtc RTC_LOG sink
            // (target "libwebrtc") reaches NSLog while diagnosing call audio.
            log::LevelFilter::Debug
        };
        let _ = log::set_logger(&NsLogLogger).map(|()| log::set_max_level(level));

        std::panic::set_hook(Box::new(|info| {
            nslog(&format!("HUSHROOM PANIC: {info}"));
        }));

        // WebRTC's shared call-audio config snapshots the AVAudioSession
        // category/mode at first use; repair it before any call can race a
        // SoloAmbient session into the process-wide configuration.
        mic::fix_webrtc_audio_config();

        gpui_mobile::ios::ffi::set_app_callback_with_assets(
            hushroom::mobile_asset_source(),
            Box::new(|cx| {
                let _ = hushroom_core::init_tls();

                let data_dir = match context::ios_data_dir() {
                    Ok(dir) => dir,
                    Err(err) => {
                        log::error!("Hushroom iOS cannot start: {err}");
                        cx.quit();
                        return;
                    }
                };

                // tracing has no subscriber on this platform unless one is
                // installed here — without it every hushroom-core diagnostic,
                // the voice join path included, evaporates. The file sits in
                // the app container, readable through simctl on desktop.
                hushroom_core::logging::init_to_file(&data_dir.join("hushroom.log"));

                install_ios_hooks();

                let initial_link = deeplink::get_initial_link().ok().flatten();
                let runtime = match BackgroundRuntime::new() {
                    Ok(rt) => rt,
                    Err(err) => {
                        log::error!("BackgroundRuntime::new failed: {err}");
                        cx.quit();
                        return;
                    }
                };

                log::info!("Hushroom iOS booting");
                hushroom::boot_app_mobile(cx, runtime, data_dir, initial_link);
            }),
        );
    }

    /// Called from the Swift shell when the user taps a local notification.
    /// `payload` is the room id the notification carried; ownership of the
    /// string copy stays on the Rust side — the caller releases its own.
    ///
    /// # Safety
    /// `payload` must be a valid, null-terminated UTF-8 C string.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn hushroom_ios_notify_room_tap(payload: *const std::ffi::c_char) {
        if payload.is_null() {
            return;
        }
        let room = unsafe { std::ffi::CStr::from_ptr(payload) }
            .to_string_lossy()
            .into_owned();
        if room.is_empty() {
            return;
        }
        hushroom::platform_hooks::push_room_open(&room);
    }
}
