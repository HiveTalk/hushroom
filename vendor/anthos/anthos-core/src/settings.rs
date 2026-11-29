//! Framework-wide global application settings (`anthos-core`).
//!
//! Provides [`GlobalAppSettings`], a first-class GPUI [`Global`] that coordinates
//! appearance mode (`Light` / `Dark` / `System`), full-stack color [`BaseColor`] palette,
//! corner [`RadiusPreset`], [`UiScale`] rem sizing, reduced motion (`motion::set_reduced_motion`),
//! and global [`CodeEditor`] defaults across every surface in an Anthos multi-app platform.

use std::sync::{Arc, LazyLock};

use gpui::{px, App, Global, Pixels, Window, WindowAppearance};

use crate::motion;
use crate::theme::{Appearance, BaseColor, StyleProfile, Theme, ThemeMode};

/// Semantic corner-radius presets inspired by `shadcn/ui` v4 (`--radius`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum RadiusPreset {
    /// `0px` — crisp architectural brutalist corners.
    Sharp,
    /// `5px` — subtle compact rounding.
    Subtle,
    /// `8px` — balanced desktop rounding.
    Balanced,
    /// `10px` — canonical `shadcn/ui` v4 default (`0.625rem`).
    #[default]
    Default,
    /// `14px` — soft editorial rounding.
    Rounded,
}

impl RadiusPreset {
    pub const ALL: [Self; 5] = [
        Self::Sharp,
        Self::Subtle,
        Self::Balanced,
        Self::Default,
        Self::Rounded,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sharp => "Sharp (0px)",
            Self::Subtle => "Subtle (5px)",
            Self::Balanced => "Balanced (8px)",
            Self::Default => "Default (10px)",
            Self::Rounded => "Rounded (14px)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Sharp => "0px",
            Self::Subtle => "5px",
            Self::Balanced => "8px",
            Self::Default => "10px",
            Self::Rounded => "14px",
        }
    }

    pub fn pixels(self) -> Pixels {
        match self {
            Self::Sharp => px(0.0),
            Self::Subtle => px(5.0),
            Self::Balanced => px(8.0),
            Self::Default => px(10.0),
            Self::Rounded => px(14.0),
        }
    }

    pub fn to_index(self) -> u8 {
        match self {
            Self::Sharp => 0,
            Self::Subtle => 1,
            Self::Balanced => 2,
            Self::Default => 3,
            Self::Rounded => 4,
        }
    }

    pub fn from_index(idx: u8) -> Self {
        match idx {
            0 => Self::Sharp,
            1 => Self::Subtle,
            2 => Self::Balanced,
            4 => Self::Rounded,
            _ => Self::Default,
        }
    }
}

/// Global UI typography & spacing scale (`window.set_rem_size`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum UiScale {
    /// `14.5px` base rem — dense multi-pane workstation layout.
    Compact,
    /// `16.0px` base rem — standard `shadcn/ui` desktop proportion.
    #[default]
    Default,
    /// `17.5px` base rem — relaxed high-DPI reading density.
    Comfortable,
}

impl UiScale {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Default, Self::Comfortable];

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact (90%)",
            Self::Default => "Default (100%)",
            Self::Comfortable => "Comfortable (110%)",
        }
    }

    pub fn rem_pixels(self) -> Pixels {
        match self {
            Self::Compact => px(14.5),
            Self::Default => px(16.0),
            Self::Comfortable => px(17.5),
        }
    }

    pub fn to_index(self) -> u8 {
        match self {
            Self::Compact => 0,
            Self::Default => 1,
            Self::Comfortable => 2,
        }
    }

    pub fn from_index(idx: u8) -> Self {
        match idx {
            0 => Self::Compact,
            2 => Self::Comfortable,
            _ => Self::Default,
        }
    }
}

/// Framework-wide global settings shared across all hosted applications in an Anthos process.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GlobalAppSettings {
    pub theme_mode: ThemeMode,
    pub palette: BaseColor,
    pub radius: RadiusPreset,
    #[serde(default)]
    pub style_profile: StyleProfile,
    pub ui_scale: UiScale,
    pub reduced_motion: bool,
    pub editor_font_size: f32,
    pub editor_line_numbers: bool,
    pub status_bar_visible: bool,
}

impl Global for GlobalAppSettings {}

/// Optional persistence hook invoked whenever [`GlobalAppSettings::apply`] commits changes.
#[derive(Clone)]
pub struct GlobalSettingsObserver(
    pub Arc<dyn Fn(&GlobalAppSettings, Option<WindowAppearance>, &mut App) + 'static>,
);

impl Global for GlobalSettingsObserver {}

/// Registers an observer invoked after [`GlobalAppSettings::apply`] updates the active theme.
pub fn set_global_settings_observer(
    cx: &mut App,
    observer: impl Fn(&GlobalAppSettings, Option<WindowAppearance>, &mut App) + 'static,
) {
    cx.set_global(GlobalSettingsObserver(Arc::new(observer)));
}

impl Default for GlobalAppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Dark,
            palette: BaseColor::Zinc,
            radius: RadiusPreset::Balanced,
            style_profile: StyleProfile::default(),
            ui_scale: UiScale::Default,
            reduced_motion: false,
            editor_font_size: 12.5,
            editor_line_numbers: true,
            status_bar_visible: true,
        }
    }
}

impl GlobalAppSettings {
    /// Resolves effective `Light` or `Dark` appearance using optional OS window appearance.
    pub fn resolved_appearance(&self, os: Option<WindowAppearance>) -> Appearance {
        Theme::resolve_mode(self.theme_mode, os.unwrap_or(WindowAppearance::Dark))
    }

    /// Builds the concrete [`Theme`] matching `palette`, `theme_mode`, `radius`, and `style_profile`.
    pub fn build_theme(&self, os: Option<WindowAppearance>) -> Theme {
        let appearance = self.resolved_appearance(os);
        Theme::new(self.palette, appearance)
            .with_radius(self.radius.pixels())
            .with_profile(self.style_profile)
    }

    /// Installs `self` as the active [`GlobalAppSettings`], synchronizes `motion::set_reduced_motion`,
    /// updates the global [`Theme`] (including corner radius), applies `rem` scaling if a `Window`
    /// is provided, and refreshes open windows.
    pub fn apply(&self, window: Option<&mut Window>, cx: &mut App) {
        motion::set_reduced_motion(self.reduced_motion);
        let os_app = window.as_ref().map(|w| w.appearance());
        if let Some(w) = window {
            w.set_rem_size(self.ui_scale.rem_pixels());
        }
        let next_theme = self.build_theme(os_app);
        cx.set_global(self.clone());
        Theme::set(next_theme, cx);
        if let Some(cb) = cx.try_global::<GlobalSettingsObserver>().map(|o| o.0.clone()) {
            cb(self, os_app, cx);
        }
    }

    /// Mutates the active [`GlobalAppSettings`] in-place and immediately applies all visual tokens.
    pub fn update(
        window: Option<&mut Window>,
        cx: &mut App,
        f: impl FnOnce(&mut GlobalAppSettings),
    ) -> GlobalAppSettings {
        let mut next = cx.app_settings().clone();
        f(&mut next);
        next.apply(window, cx);
        next
    }
}

static FALLBACK_SETTINGS: LazyLock<GlobalAppSettings> = LazyLock::new(GlobalAppSettings::default);

/// Convenience trait on [`gpui::App`] mirroring [`crate::ActiveTheme`].
pub trait ActiveAppSettings {
    fn app_settings(&self) -> &GlobalAppSettings;
}

impl ActiveAppSettings for App {
    fn app_settings(&self) -> &GlobalAppSettings {
        self.try_global::<GlobalAppSettings>()
            .unwrap_or(&FALLBACK_SETTINGS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_presets_and_theme_builder_round_trip() {
        for preset in RadiusPreset::ALL {
            assert_eq!(RadiusPreset::from_index(preset.to_index()), preset);
        }
        for scale in UiScale::ALL {
            assert_eq!(UiScale::from_index(scale.to_index()), scale);
        }

        let mut cfg = GlobalAppSettings::default();
        cfg.palette = BaseColor::Catppuccin;
        cfg.theme_mode = ThemeMode::Light;
        cfg.radius = RadiusPreset::Sharp;

        let built = cfg.build_theme(None);
        assert_eq!(built.base, BaseColor::Catppuccin);
        assert!(!built.is_dark);
        assert_eq!(built.radius_lg(), px(0.0));
        assert_eq!(built.radius_sm(), px(0.0));

        // Backward-compatible deserialization without `style_profile` field.
        let legacy_json = r#"{"theme_mode":"Light","palette":"Slate","radius":"Default","ui_scale":"Default","reduced_motion":false,"editor_font_size":13.0,"editor_line_numbers":true,"status_bar_visible":true}"#;
        let parsed: GlobalAppSettings = serde_json::from_str(legacy_json).expect("deserialize legacy settings");
        assert_eq!(parsed.style_profile, StyleProfile::Crisp);
        assert_eq!(parsed.palette, BaseColor::Slate);
    }
}
