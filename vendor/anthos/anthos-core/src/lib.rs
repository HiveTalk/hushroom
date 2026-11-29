//! # anthos-core
//!
//! Theme tokens (as a GPUI `Global`), global application settings, asset chaining,
//! opt-in internationalization, CVD-safe chart palettes, styling helpers, and motion tokens
//! shared by every Anthos crate.

pub mod assets;
pub mod binding;
pub mod brand;
pub mod capabilities;
pub mod cvd;
pub mod i18n;
pub mod motion;
pub mod settings;
pub mod spacing;

/// Cross-platform monotonic clock (`std::time::Instant` on native, `web_time::Instant` on `wasm32`).
#[cfg(not(target_family = "wasm"))]
pub use std::time::Instant;
/// Cross-platform monotonic clock (`std::time::Instant` on native, `web_time::Instant` on `wasm32`).
#[cfg(target_family = "wasm")]
pub use web_time::Instant;
pub mod stage_bus;
pub mod style;
pub mod theme;
pub mod typography;

pub use assets::{chain_assets, verify_text_system, AssetSourceExt, ChainedAssets};
pub use binding::{observe_model, ModelBinding};
pub use capabilities::{ControlSize, Disableable, InteractionState, Selectable, Sizable, WidgetStatus};
pub use cvd::{charts_for_vision, ColorVisionMode};
pub use i18n::{set_locale, tr, I18n, Locale};
pub use settings::{
    set_global_settings_observer, ActiveAppSettings, GlobalAppSettings, GlobalSettingsObserver,
    RadiusPreset, UiScale,
};
pub use spacing::{concentric_radius, DensityTier, Space, SpacingTokens};
pub use stage_bus::{publish_stage_param, set_stage_param_sink, StageOriginId, StageParamSink};
pub use style::{
    inner_radius, is_focus_visible, modal_shadow, popover_shadow, raised_shadow, refine_style,
    shadow_xs, StyledExt,
};
pub use theme::{
    parse_hex_color, relative_luminance, wcag_contrast, ActiveTheme, Appearance, BaseColor,
    StyleProfile, SyntaxTheme, Theme, ThemeMode,
};
pub use typography::{TextRole, TextSpec};

/// Writing direction token (`shadcn/ui` v4 `direction.tsx` equivalent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

/// Install the default global settings, theme, and [`I18n`] catalog if the application has not set one.
pub fn init(cx: &mut gpui::App) {
    if !cx.has_global::<GlobalAppSettings>() {
        cx.set_global(GlobalAppSettings::default());
    }
    if !cx.has_global::<Theme>() {
        cx.set_global(Theme::default());
    }
    if !cx.has_global::<I18n>() {
        cx.set_global(I18n::new());
    }
}
