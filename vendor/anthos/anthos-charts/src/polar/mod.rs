//! Polar GPU charts: [`PieChart`] (Pie & Donut), [`RadarChart`], and [`RadialChart`].

mod pie;
mod radar;
mod radial;

pub use radar::RadarChart;
pub use radial::{RadialBar, RadialChart};

use gpui::{ElementId, IntoElement, SharedString};

// ---------------------------------------------------------------------------
// PieChart & Donut
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct PieSlice {
    pub label: SharedString,
    pub value: f32,
    pub color_index: usize,
}

impl PieSlice {
    pub fn new(label: impl Into<SharedString>, value: f32, color_index: usize) -> Self {
        Self {
            label: label.into(),
            value: value.max(0.0),
            color_index,
        }
    }
}

#[derive(IntoElement)]
pub struct PieChart {
    pub(super) id: ElementId,
    pub(super) slices: Vec<PieSlice>,
    pub(super) inner_radius_ratio: f32,
    pub(super) diameter: f32,
    pub(super) active_index: Option<usize>,
    pub(super) center_title: Option<SharedString>,
    pub(super) center_subtitle: Option<SharedString>,
    pub(super) pad_angle_rad: f32,
    pub(super) show_legend: bool,
}

impl PieChart {
    pub fn new(id: impl Into<ElementId>, slices: Vec<PieSlice>) -> Self {
        Self {
            id: id.into(),
            slices,
            inner_radius_ratio: 0.0,
            diameter: 200.0,
            active_index: None,
            center_title: None,
            center_subtitle: None,
            pad_angle_rad: 0.0,
            show_legend: true,
        }
    }

    /// Convert to a Donut chart (`0.60` matches `shadcn/ui`'s `innerRadius={60}`).
    pub fn donut(mut self, ratio: f32) -> Self {
        self.inner_radius_ratio = ratio.clamp(0.0, 0.85);
        self
    }

    pub fn diameter(mut self, px_size: f32) -> Self {
        self.diameter = px_size.max(110.0);
        self
    }

    pub fn active_index(mut self, idx: Option<usize>) -> Self {
        self.active_index = idx;
        self
    }

    pub fn center_label(
        mut self,
        title: impl Into<SharedString>,
        subtitle: impl Into<SharedString>,
    ) -> Self {
        self.center_title = Some(title.into());
        self.center_subtitle = Some(subtitle.into());
        self
    }

    pub fn separator(mut self, separated: bool) -> Self {
        self.pad_angle_rad = if separated { 0.025 } else { 0.0 };
        self
    }

    pub fn show_legend(mut self, show: bool) -> Self {
        self.show_legend = show;
        self
    }
}
