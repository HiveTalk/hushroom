//! # anthos-charts
//!
//! Pure-Rust GPU vector charting engine (`recharts` equivalent for `shadcn/ui` v4).
//!
//! Built directly on GPUI's `lyon` tessellator ([`gpui::PathBuilder`]) and
//! [`gpui::linear_gradient`], reading colors dynamically from `cx.theme().chart[0..5]`
//! so switching base palettes or Light/Dark mode updates every chart in 0ms.

pub mod cartesian;
mod container;
pub mod flow;
mod helpers;
pub mod hierarchical;
pub mod matrix;
pub mod polar;

pub use cartesian::{AreaChart, BarChart, BarLayout, LineChart};
pub use container::ChartContainer;
pub use flow::{
    compute_waterfall_bars, FunnelChart, FunnelStage, GanttChart, GanttTask, WaterfallBarGeom,
    WaterfallChart, WaterfallStep,
};
pub use helpers::nice_axis_ceil;
pub use hierarchical::{
    layout_treemap_rects, SankeyChart, SankeyLink, SankeyNode, Treemap, TreemapNode, TreemapRect,
};
pub use matrix::{
    compute_five_number_summary, BoxPlot, BoxPlotGroup, Heatmap,
};
pub use polar::{PieChart, PieSlice, RadarChart, RadialBar, RadialChart};

pub(crate) use helpers::{
    format_metric, render_floating_tooltip, render_static_legend, trace_curve_through,
};

use gpui::SharedString;

/// Single `(label, value)` datum used by simple single-series builders.
#[derive(Clone, Debug)]
pub struct ChartDataPoint {
    pub label: SharedString,
    pub value: f32,
}

impl ChartDataPoint {
    pub fn new(label: impl Into<SharedString>, value: f32) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

/// Named numeric series bound to a `Theme::chart[color_index % 5]` semantic slot.
#[derive(Clone, Debug)]
pub struct ChartSeries {
    pub name: SharedString,
    pub values: Vec<f32>,
    pub color_index: usize,
}

impl ChartSeries {
    pub fn new(name: impl Into<SharedString>, values: Vec<f32>, color_index: usize) -> Self {
        Self {
            name: name.into(),
            values,
            color_index,
        }
    }
}

/// Interpolation mode for [`AreaChart`] and [`LineChart`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CurveType {
    /// Fritsch-Carlson monotone cubic spline (never overshoots local extrema; matches Recharts `monotone`).
    #[default]
    Monotone,
    /// Straight polyline segments.
    Linear,
    /// Horizontal-then-vertical step transitions.
    Step,
}

/// Tooltip indicator style matching `shadcn/ui`'s `ChartTooltipContent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TooltipIndicator {
    #[default]
    Dot,
    Line,
    Dashed,
}
