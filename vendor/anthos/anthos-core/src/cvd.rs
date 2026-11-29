//! Color-Vision-Deficiency (CVD) safe 5-series chart palettes (`anthos-core`).
//!
//! Grounded in Okabe & Ito (2008) *Color Universal Design* and Machado et al. (2009)
//! cone-response opponent-axis models, tuned separately for light and dark surfaces
//! so every series maintains both chromaticity separation along the intact cone axis
//! and distinct perceived luminance (`L*`).

use gpui::{rgb, Hsla};

use crate::Theme;

/// Color-vision accessibility mode for multi-series charts and telemetry visualizations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ColorVisionMode {
    /// Theme-native 5-color ramp (`theme.chart`).
    #[default]
    Standard,
    /// L-cone absent (red-blind): blue/gold opponent axis with wide luminance steps, avoiding dark crimson collapse.
    ProtanopiaSafe,
    /// M-cone absent (green-blind): canonical Okabe-Ito blue, orange, bluish-green, vermilion, and reddish-purple.
    DeuteranopiaSafe,
    /// S-cone absent (blue-yellow blind): crimson/cyan L-vs-M opponent axis with strong lightness separation.
    TritanopiaSafe,
}

impl ColorVisionMode {
    pub const ALL: [ColorVisionMode; 4] = [
        ColorVisionMode::Standard,
        ColorVisionMode::ProtanopiaSafe,
        ColorVisionMode::DeuteranopiaSafe,
        ColorVisionMode::TritanopiaSafe,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ColorVisionMode::Standard => "Standard",
            ColorVisionMode::ProtanopiaSafe => "Protanopia Safe",
            ColorVisionMode::DeuteranopiaSafe => "Deuteranopia Safe",
            ColorVisionMode::TritanopiaSafe => "Tritanopia Safe",
        }
    }
}

fn hex_ramp(codes: [u32; 5]) -> [Hsla; 5] {
    codes.map(|c| rgb(c).into())
}

/// Return a 5-series chart color ramp adapted for `mode` and `theme.is_dark`.
pub fn charts_for_vision(theme: &Theme, mode: ColorVisionMode) -> [Hsla; 5] {
    match (mode, theme.is_dark) {
        (ColorVisionMode::Standard, _) => theme.chart,

        // Protanopia-safe (S-cone vs M-cone blue/amber/yellow/cerulean/violet, high ΔL*)
        (ColorVisionMode::ProtanopiaSafe, false) => {
            hex_ramp([0x005ab5, 0xe69f00, 0x0284c7, 0xb45309, 0x6d28d9])
        }
        (ColorVisionMode::ProtanopiaSafe, true) => {
            hex_ramp([0x56b4e9, 0xf0e442, 0x2b8cbe, 0xe69f00, 0xa78bfa])
        }

        // Deuteranopia-safe (Okabe-Ito 5-series tuned for light/dark contrast)
        (ColorVisionMode::DeuteranopiaSafe, false) => {
            hex_ramp([0x0072b2, 0xe69f00, 0x009e73, 0xd55e00, 0xcc79a7])
        }
        (ColorVisionMode::DeuteranopiaSafe, true) => {
            hex_ramp([0x56b4e9, 0xf59e0b, 0x2ec4b6, 0xfb7185, 0xd896ff])
        }

        // Tritanopia-safe (L-cone vs M-cone crimson/cyan/teal/coral, zero blue-yellow reliance)
        (ColorVisionMode::TritanopiaSafe, false) => {
            hex_ramp([0xdc2626, 0x0891b2, 0x881337, 0x14b8a6, 0xf97316])
        }
        (ColorVisionMode::TritanopiaSafe, true) => {
            hex_ramp([0xf87171, 0x22d3ee, 0xfca5a5, 0x14b8a6, 0xdc2626])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Appearance, BaseColor};

    #[test]
    fn cvd_palettes_have_distinct_series_across_light_and_dark() {
        let light = Theme::new(BaseColor::Zinc, Appearance::Light);
        let dark = Theme::new(BaseColor::Zinc, Appearance::Dark);

        assert_eq!(charts_for_vision(&light, ColorVisionMode::Standard), light.chart);
        assert_eq!(charts_for_vision(&dark, ColorVisionMode::Standard), dark.chart);

        for mode in ColorVisionMode::ALL {
            assert!(!mode.name().is_empty());
            for theme in [&light, &dark] {
                let ramp = theme.charts_for_vision(mode);
                for i in 0..5 {
                    for j in (i + 1)..5 {
                        assert_ne!(
                            ramp[i], ramp[j],
                            "Duplicate series color in {mode:?} (dark={})",
                            theme.is_dark
                        );
                    }
                }
            }
        }

        assert_ne!(
            dark.charts_for_vision(ColorVisionMode::ProtanopiaSafe),
            dark.charts_for_vision(ColorVisionMode::DeuteranopiaSafe)
        );
        assert_ne!(
            dark.charts_for_vision(ColorVisionMode::DeuteranopiaSafe),
            dark.charts_for_vision(ColorVisionMode::TritanopiaSafe)
        );
    }
}
