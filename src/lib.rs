//! Mobile library entry point sharing Hushroom's real GPUI + Anthos UI with Android.
//!
//! Desktop builds continue to compile `src/main.rs` directly with `feature = "desktop"`
//! so `cargo build --bin hushroom` and `cargo test --bin hushroom` stay unchanged.

#![cfg(feature = "mobile")]
#![recursion_limit = "256"]

pub extern crate kit as anthos_kit;

mod autostart;
mod build_info;
mod copy;
mod gif_search;
mod graphics;
mod icon;
mod instance;
mod keybinds;
#[cfg(feature = "cordn")]
mod keychain;
mod notify;
mod paste;
pub mod platform_hooks;
mod protocol;
pub mod sync;
mod tray;
mod ui;
mod update;

use std::{path::PathBuf, rc::Rc};

use anyhow::Result;
use hushroom_core::runtime::BackgroundRuntime;

/// Boots the real Hushroom GPUI application inside an external `gpui::Platform`
/// (such as `gpui-mobile`'s `AndroidPlatform`).
pub fn run_android(
    platform: Rc<dyn gpui::Platform>,
    runtime: BackgroundRuntime,
    root: PathBuf,
    open_link: Option<String>,
) -> Result<()> {
    ui::run_with_platform(platform, runtime, root, open_link)
}

/// The boot content of `run`'s callback, for platforms whose `Application`
/// is owned by the platform layer rather than by Hushroom. On iOS,
/// gpui-mobile's FFI builds the `Application` itself and invokes a registered
/// callback inside it, so there is nowhere to call `run_with_platform`; the
/// crate there registers this instead. Performs the same pre-window setup
/// `run_with_platform` does before its `run` call.
pub fn boot_app_mobile(
    cx: &mut gpui::App,
    runtime: BackgroundRuntime,
    root: PathBuf,
    open_link: Option<String>,
) {
    let layout = ui::layout_prefs::Layout::read(&root);
    let runtime = std::sync::Arc::new(runtime);
    let exit_reason = Rc::new(std::cell::Cell::new(None::<ui::Exit>));
    ui::views::window_bar::set_native_chrome(false);
    hushroom_core::chat::set_shown_pixels(ui::images::make_shown_pixels);
    ui::boot_app(cx, layout, runtime, root, open_link, exit_reason);
}

/// The asset source the boot expects the `Application` to carry, exposed for
/// the same reason as [`boot_app_mobile`]: gpui-mobile's
/// `set_app_callback_with_assets` is the only way to install one through its
/// FFI, and it needs the value before the callback ever runs.
pub fn mobile_asset_source() -> impl gpui::AssetSource {
    ui::assets::asset_source()
}
