//! Complete full-stack design tokens & curated color palettes (`anthos-core`).
//!
//! Combines the 5 canonical `shadcn/ui` v4 neutral bases (`Zinc`, `Slate`, `Stone`, `Neutral`,
//! `Gray`) with 7 complete, authentic developer & editorial palettes (`Catppuccin`, `Solarized`,
//! `Tokyo Night`, `Nord`, `Gruvbox`, `Rosé Pine`, `Dracula`) where every surface (`background`,
//! `card`, `sidebar`, `muted`, `border`, `primary`, `chart[0..5]`, and `SyntaxTheme`) rethemes
//! cohesively in both `Light` and `Dark` appearances.

mod base;
mod builder;
mod curated;
mod profile;
mod syntax;
#[cfg(test)]
mod tests;

use std::sync::LazyLock;

use gpui::{px, rgb, App, Global, Hsla, Pixels, SharedString, WindowAppearance};

pub use base::{Appearance, BaseColor, ThemeMode};
pub use builder::{parse_hex_color, relative_luminance, wcag_contrast};
pub use profile::StyleProfile;
pub use syntax::SyntaxTheme;

pub(super) fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub(super) fn white(alpha: f32) -> Hsla {
    Hsla { h: 0.0, s: 0.0, l: 1.0, a: alpha }
}

/// Complete shadcn/ui v4 + curated design token set.
#[derive(Clone, Debug)]
pub struct Theme {
    pub is_dark: bool,
    pub base: BaseColor,
    pub profile: StyleProfile,
    pub background: Hsla,
    pub foreground: Hsla,
    pub card: Hsla,
    pub card_foreground: Hsla,
    pub popover: Hsla,
    pub popover_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub destructive: Hsla,
    pub destructive_foreground: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    pub chart: [Hsla; 5],
    pub syntax: SyntaxTheme,
    pub sidebar: Hsla,
    pub sidebar_foreground: Hsla,
    pub sidebar_primary: Hsla,
    pub sidebar_primary_foreground: Hsla,
    pub sidebar_accent: Hsla,
    pub sidebar_accent_foreground: Hsla,
    pub sidebar_border: Hsla,
    pub sidebar_ring: Hsla,
    /// `--radius` (shadcn v4 default: 0.625rem = 10px).
    pub radius: Pixels,
    pub font_sans: SharedString,
    pub font_mono: SharedString,
}

impl Global for Theme {}

impl Theme {
    pub fn appearance(&self) -> Appearance {
        if self.is_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }

    pub fn variant_name(&self) -> &'static str {
        self.base.variant_name(self.appearance())
    }

    pub fn with_radius(mut self, radius: Pixels) -> Self {
        self.radius = radius.max(px(0.0));
        self
    }

    pub fn with_profile(mut self, profile: StyleProfile) -> Self {
        self.profile = profile;
        self
    }

    /// Profile-scaled border color (`Theme::border` with alpha scaled by `profile.border_alpha_scale()`).
    pub fn effective_border(&self) -> Hsla {
        self.border
            .opacity((self.border.a * self.profile.border_alpha_scale()).clamp(0.0, 1.0))
    }

    /// Profile-scaled corner radius for controls, preserving `0px` on sharp themes.
    pub fn control_radius(&self, base_radius: Pixels) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            px((f32::from(base_radius) * self.profile.radius_scale()).max(0.0))
        }
    }

    /// Profile-aware card surface background (translucent under [`StyleProfile::Glass`]).
    pub fn card_surface_bg(&self) -> Hsla {
        match self.profile {
            StyleProfile::Glass => self.card.opacity(if self.is_dark { 0.72 } else { 0.82 }),
            _ => self.card,
        }
    }

    pub fn radius_xs(&self) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            (self.radius - px(6.0)).max(px(1.5))
        }
    }
    pub fn radius_sm(&self) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            (self.radius - px(4.0)).max(px(2.0))
        }
    }
    pub fn radius_md(&self) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            (self.radius - px(2.0)).max(px(3.0))
        }
    }
    pub fn radius_lg(&self) -> Pixels {
        self.radius.max(px(0.0))
    }
    pub fn radius_xl(&self) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            self.radius + px(4.0)
        }
    }

    /// Full pill / circle corner radius for `Div` elements (`0px` when `RadiusPreset::Sharp`).
    ///
    /// Note: Never pass `radius_full()` to raw `gpui::quad`/`gpui::fill` — use
    /// [`Self::radius_half`] instead so DirectX SDF radii never exceed half the extent.
    pub fn radius_full(&self) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            px(9999.0)
        }
    }

    /// Safe pill / circular corner radius clamped to `extent * 0.5` (`0px` when `RadiusPreset::Sharp`).
    pub fn radius_half(&self, extent: Pixels) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            (extent * 0.5).max(px(0.0))
        }
    }

    /// Semantic spacing tokens (`xxs..xxl`) following the `gpui-kit` desktop spatial grammar.
    pub const fn spacing_tokens(&self) -> crate::SpacingTokens {
        crate::SpacingTokens::DEFAULT
    }

    /// Resolves a semantic [`Space`](crate::Space) token against the active spacing scale.
    pub const fn space(&self, token: crate::Space) -> Pixels {
        token.resolve(&self.spacing_tokens())
    }

    /// Density-specific spacing tokens (`Compact`, `Default`, `Comfortable`).
    pub const fn spacing_for(&self, density: crate::DensityTier) -> crate::SpacingTokens {
        crate::SpacingTokens::for_density(density)
    }

    /// Concentric inner corner radius `max(0, outer - gap)`, clamped to `0px` on sharp themes.
    pub fn concentric_radius(&self, outer: Pixels, gap: Pixels) -> Pixels {
        if self.radius <= px(0.5) {
            px(0.0)
        } else {
            crate::concentric_radius(outer, gap)
        }
    }

    /// Hyperlink foreground accent token matching `Theme::primary`.
    pub fn link(&self) -> Hsla {
        self.primary
    }

    pub fn scrim(&self) -> Hsla {
        Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.50 }
    }

    pub fn input_surface(&self) -> Hsla {
        if self.is_dark {
            self.input.opacity(0.30)
        } else {
            self.background
        }
    }

    pub fn input_surface_hover(&self) -> Hsla {
        if self.is_dark {
            self.input.opacity(0.50)
        } else {
            self.accent
        }
    }

    pub fn input_border(&self) -> Hsla {
        if self.is_dark {
            self.input
        } else {
            self.border
        }
    }

    pub fn ghost_hover(&self) -> Hsla {
        if self.is_dark {
            self.accent.opacity(0.50)
        } else {
            self.accent
        }
    }

    pub fn destructive_surface(&self) -> Hsla {
        if self.is_dark {
            self.destructive.opacity(0.60)
        } else {
            self.destructive
        }
    }

    /// Semantic verified/passing status accent (`Evidence` verified, clean git tree, completed wave).
    pub fn status_success(&self) -> Hsla {
        self.chart[1]
    }

    /// Low-alpha surface tint paired with [`Self::status_success`].
    pub fn status_success_surface(&self) -> Hsla {
        self.chart[1].opacity(if self.is_dark { 0.16 } else { 0.12 })
    }

    /// Semantic Human-in-the-Loop pending/caution accent (`WaitingApproval`, dirty buffer, attenuated scope).
    pub fn status_warning(&self) -> Hsla {
        self.chart[2]
    }

    /// Low-alpha surface tint paired with [`Self::status_warning`].
    pub fn status_warning_surface(&self) -> Hsla {
        self.chart[2].opacity(if self.is_dark { 0.18 } else { 0.14 })
    }

    /// Semantic active telemetry accent (live SSE stream, active DAG wave, connected Nostr/QUIC peer).
    pub fn status_active(&self) -> Hsla {
        self.chart[0]
    }

    /// Low-alpha surface tint paired with [`Self::status_active`].
    pub fn status_active_surface(&self) -> Hsla {
        self.chart[0].opacity(if self.is_dark { 0.16 } else { 0.12 })
    }

    /// Subtle recessed backdrop for infinite whiteboards, DAG node grids, and code gutters.
    pub fn surface_sunken(&self) -> Hsla {
        self.muted.opacity(if self.is_dark { 0.35 } else { 0.55 })
    }

    /// 5-series chart ramp adapted for [`crate::cvd::ColorVisionMode`].
    pub fn charts_for_vision(&self, mode: crate::cvd::ColorVisionMode) -> [Hsla; 5] {
        crate::cvd::charts_for_vision(self, mode)
    }

    pub fn switch_unchecked_track(&self) -> Hsla {
        if self.is_dark {
            self.input.opacity(0.80)
        } else {
            self.input
        }
    }

    pub fn switch_thumb(&self, checked: bool) -> Hsla {
        if self.is_dark {
            if checked {
                self.primary_foreground
            } else {
                self.foreground
            }
        } else {
            self.background
        }
    }

    pub fn set(theme: Theme, cx: &mut App) {
        cx.set_global(theme);
        cx.refresh_windows();
    }

    pub fn set_appearance(appearance: Appearance, cx: &mut App) {
        let cur = cx.theme();
        let base = cur.base;
        let radius = cur.radius;
        let profile = cur.profile;
        Self::set(Theme::new(base, appearance).with_radius(radius).with_profile(profile), cx);
    }

    pub fn set_base(base: BaseColor, cx: &mut App) {
        let cur = cx.theme();
        let appearance = cur.appearance();
        let radius = cur.radius;
        let profile = cur.profile;
        Self::set(Theme::new(base, appearance).with_radius(radius).with_profile(profile), cx);
    }

    pub fn resolve_mode(mode: ThemeMode, os: WindowAppearance) -> Appearance {
        match mode {
            ThemeMode::Light => Appearance::Light,
            ThemeMode::Dark => Appearance::Dark,
            ThemeMode::System => match os {
                WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
            },
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

static FALLBACK_THEME: LazyLock<Theme> = LazyLock::new(Theme::dark);

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.try_global::<Theme>().unwrap_or(&FALLBACK_THEME)
    }
}
