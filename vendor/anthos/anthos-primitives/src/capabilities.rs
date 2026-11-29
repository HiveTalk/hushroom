//! Shared component capability traits and uniform control sizing tokens.
//!
//! Re-exports [`ControlSize`], [`Sizable`], [`Disableable`], and [`Selectable`]
//! from `anthos-core` so lower (`Icon`, `Input`, `SmoothScrollViewport`) and
//! higher (`anthos-ui`, `anthos-kit`) layers share one canonical trait contract.

pub use anthos_core::{ControlSize, Disableable, Selectable, Sizable};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_size_metrics_and_defaults() {
        assert_eq!(ControlSize::default(), ControlSize::Md);
        assert_eq!(ControlSize::ALL.len(), 4);

        let heights = ControlSize::ALL.map(ControlSize::height_px);
        assert_eq!(heights, [24.0, 32.0, 36.0, 40.0]);

        let fonts = ControlSize::ALL.map(ControlSize::font_px);
        assert_eq!(fonts, [11.0, 13.0, 14.0, 15.0]);

        let pads = ControlSize::ALL.map(ControlSize::pad_x_px);
        assert_eq!(pads, [8.0, 12.0, 16.0, 20.0]);

        let icons = ControlSize::ALL.map(ControlSize::icon_px);
        assert_eq!(icons, [12.0, 14.0, 16.0, 18.0]);

        let labels = ControlSize::ALL.map(ControlSize::label);
        assert_eq!(labels, ["XS", "SM", "MD", "LG"]);
    }
}
