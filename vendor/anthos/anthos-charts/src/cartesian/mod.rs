//! Cartesian GPU charts: [`AreaChart`], [`LineChart`], and [`BarChart`].

mod bar;
mod bar_vertical;
mod line_area;

pub use bar::{BarChart, BarLayout};

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window};

use crate::{ChartSeries, CurveType, TooltipIndicator};
use line_area::render_line_or_area;

// ---------------------------------------------------------------------------
// AreaChart
// ---------------------------------------------------------------------------

#[derive(IntoElement)]
pub struct AreaChart {
    id: ElementId,
    categories: Vec<SharedString>,
    series: Vec<ChartSeries>,
    curve: CurveType,
    stacked: bool,
    gradient: bool,
    show_dots: bool,
    show_y_axis: bool,
    show_legend: bool,
    indicator: TooltipIndicator,
    height: f32,
    min_y_ceiling: f32,
}

impl AreaChart {
    pub fn new(
        id: impl Into<ElementId>,
        categories: Vec<impl Into<SharedString>>,
        series: Vec<ChartSeries>,
    ) -> Self {
        Self {
            id: id.into(),
            categories: categories.into_iter().map(Into::into).collect(),
            series,
            curve: CurveType::Monotone,
            stacked: false,
            gradient: true,
            show_dots: false,
            show_y_axis: false,
            show_legend: false,
            indicator: TooltipIndicator::Dot,
            height: 210.0,
            min_y_ceiling: 0.0,
        }
    }

    pub fn curve(mut self, curve: CurveType) -> Self {
        self.curve = curve;
        self
    }

    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn gradient(mut self, gradient: bool) -> Self {
        self.gradient = gradient;
        self
    }

    pub fn show_dots(mut self, show_dots: bool) -> Self {
        self.show_dots = show_dots;
        self
    }

    pub fn show_y_axis(mut self, show: bool) -> Self {
        self.show_y_axis = show;
        self
    }

    pub fn show_legend(mut self, show: bool) -> Self {
        self.show_legend = show;
        self
    }

    pub fn indicator(mut self, indicator: TooltipIndicator) -> Self {
        self.indicator = indicator;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(90.0);
        self
    }

    pub fn min_y_ceiling(mut self, ceiling: f32) -> Self {
        if ceiling.is_finite() && ceiling > 0.0 {
            self.min_y_ceiling = ceiling;
        }
        self
    }
}

impl RenderOnce for AreaChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        render_line_or_area(
            self.id,
            self.categories,
            self.series,
            self.curve,
            true,
            self.stacked,
            self.gradient,
            self.show_dots,
            false,
            self.show_y_axis,
            self.show_legend,
            self.indicator,
            self.height,
            self.min_y_ceiling,
            window,
            cx,
        )
    }
}

// ---------------------------------------------------------------------------
// LineChart
// ---------------------------------------------------------------------------

#[derive(IntoElement)]
pub struct LineChart {
    id: ElementId,
    categories: Vec<SharedString>,
    series: Vec<ChartSeries>,
    curve: CurveType,
    show_dots: bool,
    dashed: bool,
    show_y_axis: bool,
    show_legend: bool,
    indicator: TooltipIndicator,
    height: f32,
    min_y_ceiling: f32,
}

impl LineChart {
    pub fn new(
        id: impl Into<ElementId>,
        categories: Vec<impl Into<SharedString>>,
        series: Vec<ChartSeries>,
    ) -> Self {
        Self {
            id: id.into(),
            categories: categories.into_iter().map(Into::into).collect(),
            series,
            curve: CurveType::Monotone,
            show_dots: false,
            dashed: false,
            show_y_axis: false,
            show_legend: false,
            indicator: TooltipIndicator::Line,
            height: 210.0,
            min_y_ceiling: 0.0,
        }
    }

    pub fn curve(mut self, curve: CurveType) -> Self {
        self.curve = curve;
        self
    }

    pub fn show_dots(mut self, show_dots: bool) -> Self {
        self.show_dots = show_dots;
        self
    }

    pub fn dashed(mut self, dashed: bool) -> Self {
        self.dashed = dashed;
        self
    }

    pub fn show_y_axis(mut self, show: bool) -> Self {
        self.show_y_axis = show;
        self
    }

    pub fn show_legend(mut self, show: bool) -> Self {
        self.show_legend = show;
        self
    }

    pub fn indicator(mut self, indicator: TooltipIndicator) -> Self {
        self.indicator = indicator;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(90.0);
        self
    }

    pub fn min_y_ceiling(mut self, ceiling: f32) -> Self {
        if ceiling.is_finite() && ceiling > 0.0 {
            self.min_y_ceiling = ceiling;
        }
        self
    }
}

impl RenderOnce for LineChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        render_line_or_area(
            self.id,
            self.categories,
            self.series,
            self.curve,
            false,
            false,
            false,
            self.show_dots,
            self.dashed,
            self.show_y_axis,
            self.show_legend,
            self.indicator,
            self.height,
            self.min_y_ceiling,
            window,
            cx,
        )
    }
}
