//! Hushroom's application state and native network services, independent of the UI.
//! Cordn is the `cordn` Cargo feature.

use anyhow::Context;
/// What a client may use of the Cordn protocol crate directly: parsing and
/// building share links, and the built-in emoji packs. Everything else about
/// an account goes through [`chat`]'s commands and events, so a client never
/// holds the protocol's runtime or store.
#[cfg(feature = "cordn")]
pub mod cordn {
    pub use hushroom_cordn::codec::nip30::{BuiltInPack, Nip30};
    pub use hushroom_cordn::group_ref::GroupRef;
    pub use hushroom_cordn::instance;
    pub use hushroom_cordn::links;
    pub use hushroom_cordn::nostr::references;
    pub use hushroom_cordn::nostr::bech32::{encode_npub, normalize_pubkey};
    pub use hushroom_cordn::device_key;
}

pub mod application;
mod audio_io;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use audio_io::install_mic_permission_hook;
pub use audio_io::set_windows_effects;
pub mod backend;
pub mod calendar_event;
pub mod camera;
pub mod chat;
pub mod cli;
pub mod clock;
pub mod emoticons;
pub mod frames;
#[cfg(feature = "cordn")]
pub mod git_links;
pub mod leveling;
pub mod links;
pub mod logging;
pub mod mention;
mod message_search;
pub mod meter;
pub mod network;
pub mod noise;
pub mod people_directory;
pub mod picture;
pub mod push_to_talk;
mod reference_text;
pub mod runtime;
pub mod sounds;
pub mod spoiler;
pub mod sync_pass;
#[cfg(feature = "cordn")]
pub mod cordn_chat;
#[cfg(all(feature = "cordn", feature = "voice"))]
mod cordn_voice;
pub mod video;
pub mod video_player;
pub mod voice;
pub mod voice_roster;
pub mod volume;

/// Install the TLS provider before starting the account or calling services.
pub fn init_tls() -> anyhow::Result<()> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("could not initialize the TLS provider"))
}

/// Where Hushroom keeps its sessions and local settings unless given --data-dir.
pub fn default_directory() -> anyhow::Result<std::path::PathBuf> {
    user_directory().context("could not find an application data directory; pass --data-dir")
}

/// Hushroom's own directory for this user, whichever `--data-dir` a start was
/// given. Nothing is made there.
pub fn user_directory() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("org", "hivetalk", "Hushroom")
        .map(|dirs| dirs.data_local_dir().to_owned())
}

/// Check linked native services without a session, network request or audio device.
pub async fn check_build() {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    #[cfg(feature = "cordn")]
    hushroom_cordn::smoke_check();
}

/// Initialize LiveKit's Android WebRTC `JavaVM` and classloader from `JNI_OnLoad`.
///
/// Must be called on a Java thread whose context classloader is the APK's
/// `PathClassLoader` (such as `JNI_OnLoad`), not from a native pthread.
///
/// # Safety
/// `vm` must be a valid `JavaVM*`.
#[cfg(all(target_os = "android", feature = "voice"))]
pub unsafe fn init_android_webrtc_jvm(vm: *mut std::ffi::c_void) {
    unsafe { webrtc_sys::android::ffi::init_android(vm.cast()) }
}

/// Initialize LiveKit's Android WebRTC JVM and application `Context` for
/// `PlatformAudio` and hardware video codecs.
///
/// # Safety
/// `vm` must be a valid `JavaVM*` and `context` must be a valid Android
/// `Context` `jobject` pointer (such as from `android_activity::AndroidApp`).
#[cfg(all(target_os = "android", feature = "voice"))]
pub unsafe fn init_android_webrtc(
    vm: *mut std::ffi::c_void,
    context: *mut std::ffi::c_void,
) -> bool {
    unsafe { webrtc_sys::android::ffi::init_android_context(vm.cast(), context as usize) }
}
