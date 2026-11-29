//! Orthogonal multiplatform axis types shared across Desktop `.exe`, Android `.apk`, and Web:
//! - [`PlatformFlavor`] (`Desktop` vs `AndroidNative` vs `Web`)
//! - [`InputModality`] (`PointerMouse` vs `TouchPrimary`)
//! - [`HapticKind`] + [`trigger_haptic`] bridge to OS haptics
//! - [`PredictiveBackState`] + [`GlobalPredictiveBack`] for Android predictive-back choreography
//! - [`HostWindowInsets`] + [`GlobalHostInsets`] updated live from Android `WindowInsets` / IME.

use std::sync::Arc;

use gpui::{App, Global};

use crate::viewport::SafeAreaInsets;

/// Orthogonal UI idiom / target flavor decoupled from physical viewport width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum PlatformFlavor {
    #[default]
    Desktop,
    AndroidNative,
    Web,
}

impl PlatformFlavor {
    /// Native flavor selected at compile time for the current binary target.
    #[inline]
    pub const fn host_default() -> Self {
        if cfg!(target_os = "android") {
            Self::AndroidNative
        } else if cfg!(target_family = "wasm") {
            Self::Web
        } else {
            Self::Desktop
        }
    }

    #[inline]
    pub const fn is_android(self) -> bool {
        matches!(self, Self::AndroidNative)
    }

    #[inline]
    pub const fn is_desktop(self) -> bool {
        matches!(self, Self::Desktop)
    }

    #[inline]
    pub const fn is_web(self) -> bool {
        matches!(self, Self::Web)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Desktop",
            Self::AndroidNative => "Android M3",
            Self::Web => "Web",
        }
    }
}

/// Primary interaction modality driving target spacing, hover discipline, and drag slops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum InputModality {
    #[default]
    PointerMouse,
    TouchPrimary,
}

impl InputModality {
    #[inline]
    pub const fn is_touch(self) -> bool {
        matches!(self, Self::TouchPrimary)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PointerMouse => "Pointer",
            Self::TouchPrimary => "Touch",
        }
    }
}

/// Semantic haptic impulse routed to [`GlobalHapticSink`] (`HapticFeedbackConstants` on Android).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum HapticKind {
    #[default]
    None = 0,
    Tick = 1,
    Confirm = 2,
    Reject = 3,
    LongPress = 4,
    GestureThreshold = 5,
}

impl HapticKind {
    #[inline]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Tick,
            2 => Self::Confirm,
            3 => Self::Reject,
            4 => Self::LongPress,
            5 => Self::GestureThreshold,
            _ => Self::None,
        }
    }
}

/// Platform callback invoked by [`trigger_haptic`] to enqueue a native OS haptic pulse.
#[derive(Clone)]
pub struct GlobalHapticSink(pub Arc<dyn Fn(HapticKind) + Send + Sync>);

impl Global for GlobalHapticSink {}

/// Installs the process-wide haptic sink (`anthos-android-platform` or desktop test double).
pub fn set_haptic_sink(sink: Arc<dyn Fn(HapticKind) + Send + Sync>, cx: &mut App) {
    cx.set_global(GlobalHapticSink(sink));
}

/// Emits a non-blocking platform haptic pulse when running under a capable host.
pub fn trigger_haptic(kind: HapticKind, cx: &App) {
    if kind != HapticKind::None
        && let Some(sink) = cx.try_global::<GlobalHapticSink>()
    {
        (sink.0)(kind);
    }
}

/// Live progress snapshot from Android 14+ `OnBackPressedCallback` predictive back gestures.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PredictiveBackState {
    pub active: bool,
    pub progress: f32,
    pub from_left_edge: bool,
}

/// Global holder for live [`PredictiveBackState`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct GlobalPredictiveBack(pub PredictiveBackState);

impl Global for GlobalPredictiveBack {}

/// Reads the current Android predictive back gesture state.
pub fn predictive_back(cx: &App) -> PredictiveBackState {
    cx.try_global::<GlobalPredictiveBack>()
        .map(|g| g.0)
        .unwrap_or_default()
}

/// Updates the active predictive back state (`anthos-android-platform` / simulator).
pub fn set_predictive_back(state: PredictiveBackState, cx: &mut App) {
    cx.set_global(GlobalPredictiveBack(state));
}

/// Live OS-reported safe-area & soft-keyboard insets (in logical dp).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct HostWindowInsets {
    pub safe_area: SafeAreaInsets,
    pub ime_bottom_px: f32,
}

/// Global holder for host-supplied [`HostWindowInsets`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct GlobalHostInsets(pub HostWindowInsets);

impl Global for GlobalHostInsets {}

/// Reads the live host-provided window & IME insets.
pub fn host_window_insets(cx: &App) -> HostWindowInsets {
    cx.try_global::<GlobalHostInsets>()
        .map(|g| g.0)
        .unwrap_or_default()
}

/// Publishes live OS safe-area & animated IME bottom insets from the platform host.
pub fn set_host_window_insets(insets: HostWindowInsets, cx: &mut App) {
    cx.set_global(GlobalHostInsets(insets));
}

/// Registered app-level handler for Android hardware/gesture Back events (`true` = handled inside app).
#[derive(Clone)]
pub struct GlobalBackHandler(pub Arc<dyn Fn(&mut App) -> bool + Send + Sync>);

impl Global for GlobalBackHandler {}

/// Registers the active navigation back handler (`m3_shell`, modals, detail panes).
pub fn set_back_action(handler: Arc<dyn Fn(&mut App) -> bool + Send + Sync>, cx: &mut App) {
    cx.set_global(GlobalBackHandler(handler));
}

/// Dispatches a system Back action to the active handler; returns `false` at root screen.
pub fn dispatch_back_action(cx: &mut App) -> bool {
    if let Some(cb) = cx.try_global::<GlobalBackHandler>().map(|g| g.0.clone()) {
        cb(cx)
    } else {
        false
    }
}

