//! Semantic spatial grammar & concentric geometry tokens (`anthos-core::spacing`).
//!
//! Aligned with the `gpui-kit` Design Guides:
//! - Spacing progresses along a small, repeatable semantic scale (`xxs..xxl`: `2, 4, 8, 12, 16, 24, 32` px)
//!   so related controls stay tighter than separate groups, and separate groups stay tighter than
//!   separate sections.
//! - [`concentric_radius`] enforces `inner ≈ max(0, outer - gap)` so nested controls, chat composers,
//!   segmented controls, and cards share one visual corner center.

use gpui::{px, Pixels};

/// Application-level information density tier.
///
/// Desktop defaults to [`DensityTier::Default`]; use [`DensityTier::Compact`] for dense toolbars,
/// tables, and telemetry monitors where information density materially aids scanning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DensityTier {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl DensityTier {
    pub fn scale_factor(self) -> f32 {
        match self {
            Self::Compact => 0.75,
            Self::Default => 1.0,
            Self::Comfortable => 1.25,
        }
    }
}

/// Semantic spacing tokens projecting the `gpui-kit` spatial grammar (`2, 4, 8, 12, 16, 24, 32` px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpacingTokens {
    /// Optical correction (2 px): icon baseline nudge, hairline separator gap.
    pub xxs: Pixels,
    /// Parts of one control (4 px): menu icon/label, title/description, tight chips.
    pub xs: Pixels,
    /// Closely related controls (8 px): button icon/label, dialog footer actions, toolbar cluster.
    pub sm: Pixels,
    /// One content group (12 px): form rows, compact list padding, notification columns.
    pub md: Pixels,
    /// Separate groups in one section (16 px): panel padding, form groups, card inset.
    pub lg: Pixels,
    /// Separate sections (24 px): major blocks in a page, inspector, or settings surface.
    pub xl: Pixels,
    /// Major region boundary (32 px): empty-state breathing room, page bands.
    pub xxl: Pixels,
}

impl Default for SpacingTokens {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl SpacingTokens {
    /// Canonical `gpui-kit` desktop default spacing scale (`2, 4, 8, 12, 16, 24, 32` px).
    pub const DEFAULT: Self = Self {
        xxs: px(2.0),
        xs: px(4.0),
        sm: px(8.0),
        md: px(12.0),
        lg: px(16.0),
        xl: px(24.0),
        xxl: px(32.0),
    };

    /// Compact desktop density for toolbars, tables, trees, and telemetry monitors.
    pub const COMPACT: Self = Self {
        xxs: px(2.0),
        xs: px(4.0),
        sm: px(6.0),
        md: px(8.0),
        lg: px(12.0),
        xl: px(16.0),
        xxl: px(24.0),
    };

    /// Comfortable density for reading views, onboarding, and touch-adjacent layouts.
    pub const COMFORTABLE: Self = Self {
        xxs: px(2.0),
        xs: px(6.0),
        sm: px(10.0),
        md: px(16.0),
        lg: px(20.0),
        xl: px(28.0),
        xxl: px(40.0),
    };

    pub const fn for_density(tier: DensityTier) -> Self {
        match tier {
            DensityTier::Compact => Self::COMPACT,
            DensityTier::Default => Self::DEFAULT,
            DensityTier::Comfortable => Self::COMFORTABLE,
        }
    }
}

/// Semantic spacing selector resolving directly against [`SpacingTokens`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Space {
    None,
    Xxs,
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
    Xxl,
}

impl Space {
    #[inline]
    pub const fn resolve(self, tokens: &SpacingTokens) -> Pixels {
        match self {
            Self::None => px(0.0),
            Self::Xxs => tokens.xxs,
            Self::Xs => tokens.xs,
            Self::Sm => tokens.sm,
            Self::Md => tokens.md,
            Self::Lg => tokens.lg,
            Self::Xl => tokens.xl,
            Self::Xxl => tokens.xxl,
        }
    }
}

/// Computes a concentric inner corner radius `max(0, outer - gap)` for a nested control or surface
/// inset by `gap` inside a rounded parent of radius `outer`.
///
/// Preserves sharp corners (`0px`) whenever the outer radius is effectively sharp (`<= 0.5px`).
#[inline]
pub fn concentric_radius(outer: Pixels, gap: Pixels) -> Pixels {
    let o = f32::from(outer);
    if o <= 0.5 {
        px(0.0)
    } else {
        px((o - f32::from(gap).max(0.0)).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_tokens_preserve_strict_monotonic_hierarchy() {
        for tier in [
            DensityTier::Compact,
            DensityTier::Default,
            DensityTier::Comfortable,
        ] {
            let s = SpacingTokens::for_density(tier);
            assert!(s.xxs <= s.xs);
            assert!(s.xs < s.sm);
            assert!(s.sm < s.md);
            assert!(s.md < s.lg);
            assert!(s.lg < s.xl);
            assert!(s.xl < s.xxl);
        }
        assert_eq!(SpacingTokens::DEFAULT.xs, px(4.0));
        assert_eq!(SpacingTokens::DEFAULT.sm, px(8.0));
        assert_eq!(SpacingTokens::DEFAULT.md, px(12.0));
        assert_eq!(SpacingTokens::DEFAULT.lg, px(16.0));
        assert_eq!(SpacingTokens::DEFAULT.xl, px(24.0));
        assert_eq!(SpacingTokens::DEFAULT.xxl, px(32.0));
    }

    #[test]
    fn space_enum_resolves_monotonically_across_densities() {
        let s = SpacingTokens::DEFAULT;
        assert_eq!(Space::None.resolve(&s), px(0.0));
        assert!(Space::Xxs.resolve(&s) < Space::Xs.resolve(&s));
        assert!(Space::Xs.resolve(&s) < Space::Sm.resolve(&s));
        assert!(Space::Sm.resolve(&s) < Space::Md.resolve(&s));
        assert!(Space::Md.resolve(&s) < Space::Lg.resolve(&s));
        assert!(Space::Lg.resolve(&s) < Space::Xl.resolve(&s));
        assert!(Space::Xl.resolve(&s) < Space::Xxl.resolve(&s));
    }

    #[test]
    fn concentric_radius_tracks_outer_minus_gap_and_respects_sharp_theme() {
        assert_eq!(concentric_radius(px(14.0), px(6.0)), px(8.0));
        assert_eq!(concentric_radius(px(6.0), px(10.0)), px(0.0));
        assert_eq!(concentric_radius(px(0.0), px(4.0)), px(0.0));
    }
}
