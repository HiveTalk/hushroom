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
