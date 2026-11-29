//! Visual personality presets (`StyleProfile`) governing border hairlines,
//! shadow strength, corner rounding, and reading line-height across `Theme`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Visual style profile layered orthogonally on top of any [`super::BaseColor`] palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StyleProfile {
    /// Architectural precision: crisp 1x hairlines, calibrated neutral shadows, 1x radii.
    #[default]
    Crisp,
    /// Reading-first editorial cadence: softer hairlines, subtle elevation, generous leading.
    Editorial,
    /// Physical desktop tactility: pronounced borders and deeper raised elevation.
    Tactile,
    /// Translucent layered glass surfaces with soft borders and rounder geometry.
    Glass,
    /// Expressive social surfaces with relaxed pill-leaning corners and gentle elevation.
    Social,
}

impl StyleProfile {
    pub const ALL: [Self; 5] = [
        Self::Crisp,
        Self::Editorial,
        Self::Tactile,
        Self::Glass,
        Self::Social,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Crisp => "Crisp",
            Self::Editorial => "Editorial",
            Self::Tactile => "Tactile",
            Self::Glass => "Glass",
            Self::Social => "Social",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Crisp => "Architectural 1x hairlines, calibrated shadows, and standard radii.",
            Self::Editorial => "Softer hairlines, gentle elevation, and generous reading line-height.",
            Self::Tactile => "Reinforced borders and stronger physical depth on raised surfaces.",
            Self::Glass => "Translucent card surfaces with soft borders and rounded corners.",
            Self::Social => "Friendly expressive rounding and relaxed content spacing.",
        }
    }

    /// Multiplier applied to `Theme::border` alpha (`0.0..=1.5`).
    pub const fn border_alpha_scale(self) -> f32 {
        match self {
            Self::Crisp => 1.0,
            Self::Editorial => 0.70,
            Self::Tactile => 1.15,
            Self::Glass => 0.55,
            Self::Social => 0.65,
        }
    }

    /// Multiplier applied to popover/modal/card shadow strength (`0.0..=1.5`).
    pub const fn shadow_strength(self) -> f32 {
        match self {
            Self::Crisp => 1.0,
            Self::Editorial => 0.55,
            Self::Tactile => 1.35,
            Self::Glass => 0.85,
            Self::Social => 0.95,
        }
    }

    /// Multiplier applied to non-sharp control corner radii.
    pub const fn radius_scale(self) -> f32 {
        match self {
            Self::Crisp => 1.0,
            Self::Editorial => 0.90,
            Self::Tactile => 1.10,
            Self::Glass => 1.35,
            Self::Social => 1.45,
        }
    }

    /// Multiplier applied to body text line-height (`Body` / `BodySm`).
    pub const fn body_leading_scale(self) -> f32 {
        match self {
            Self::Crisp => 1.0,
            Self::Editorial => 1.25,
            Self::Tactile => 1.05,
            Self::Glass => 1.10,
            Self::Social => 1.15,
        }
    }

    pub const fn to_index(self) -> u8 {
        match self {
            Self::Crisp => 0,
            Self::Editorial => 1,
            Self::Tactile => 2,
            Self::Glass => 3,
            Self::Social => 4,
        }
    }

    pub const fn from_index(idx: u8) -> Self {
        match idx {
            1 => Self::Editorial,
            2 => Self::Tactile,
            3 => Self::Glass,
            4 => Self::Social,
            _ => Self::Crisp,
        }
    }
}

impl fmt::Display for StyleProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
