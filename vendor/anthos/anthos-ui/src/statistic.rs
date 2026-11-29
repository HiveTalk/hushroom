//! Executive KPI [`Statistic`] card and GPU-accelerated [`Sparkline`] (`shadcn/ui` v4).

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ElementId, FontWeight, IntoElement,
    PathBuilder, Pixels, Point, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Directional delta indicator for [`Statistic`] trend pills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrendDirection {
    Up,
    Down,
    #[default]
    Neutral,
}

#[inline]
fn normalize_sparkline_value(value: f32, min_v: f32, max_v: f32) -> f32 {
    let span = max_v - min_v;
    if !span.is_finite() || span.abs() <= 1e-6 {
        0.5
    } else {
        ((value - min_v) / span).clamp(0.0, 1.0)
    }
}

/// Compact GPU vector polyline + subtle area fill (`theme.chart[chart_series % 5]`).
#[derive(IntoElement)]
pub struct Sparkline {
    values: Vec<f32>,
    width: Pixels,
    height: Pixels,
    chart_series: usize,
    stroke_width: Pixels,
    style: StyleRefinement,
}

impl Sparkline {
    pub fn new(values: impl Into<Vec<f32>>) -> Self {
        Self {
            values: values.into(),
            width: px(80.0),
            height: px(32.0),
            chart_series: 0,
            stroke_width: px(1.75),
            style: StyleRefinement::default(),
        }
    }
    pub fn width(mut self, width: impl Into<Pixels>) -> Self { self.width = width.into(); self }
    pub fn height(mut self, height: impl Into<Pixels>) -> Self { self.height = height.into(); self }
    pub fn size(mut self, width: impl Into<Pixels>, height: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self.height = height.into();
        self
    }
    pub fn chart_series(mut self, chart_series: usize) -> Self { self.chart_series = chart_series; self }
    pub fn stroke_width(mut self, stroke_width: impl Into<Pixels>) -> Self { self.stroke_width = stroke_width.into(); self }
}

impl Styled for Sparkline {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Sparkline {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let root = div().w(self.width).h(self.height).flex_shrink_0();
        if self.values.len() < 2 {
            return refine_style(root, &self.style);
        }
        let color = cx.theme().chart[self.chart_series % 5];
        let stroke_w = self.stroke_width;
        let values = self.values;

        let plot = canvas(
            move |bounds: Bounds<Pixels>, _window, _cx| bounds,
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let n = values.len();
                if n < 2 {
                    return;
                }
                let (mut min_v, mut max_v) = (f32::INFINITY, f32::NEG_INFINITY);
                for &raw in &values {
                    let v = if raw.is_finite() { raw } else { 0.0 };
                    min_v = min_v.min(v);
                    max_v = max_v.max(v);
                }
                let usable_w = f32::from(bounds.size.width).max(1.0);
                let full_h = f32::from(bounds.size.height).max(2.0);
                let pad_y = (f32::from(stroke_w) + 1.0).min(full_h * 0.25);
                let usable_h = (full_h - pad_y * 2.0).max(1.0);
                let (origin_x, top_y, baseline_y) = (bounds.origin.x, bounds.origin.y + px(pad_y), bounds.origin.y + bounds.size.height);
                let denom = (n - 1) as f32;
                let sample_pt = |idx: usize, raw: f32| -> Point<Pixels> {
                    let v = if raw.is_finite() { raw } else { 0.0 };
                    let norm = normalize_sparkline_value(v, min_v, max_v);
                    point(origin_x + px(usable_w * (idx as f32 / denom)), top_y + px(usable_h * (1.0 - norm)))
                };

                let (first_pt, last_pt) = (sample_pt(0, values[0]), sample_pt(n - 1, values[n - 1]));
                let mut area = PathBuilder::fill();
                area.move_to(point(first_pt.x, baseline_y));
                area.line_to(first_pt);
                for (i, &raw) in values.iter().enumerate().skip(1) {
                    area.line_to(sample_pt(i, raw));
                }
                area.line_to(point(last_pt.x, baseline_y));
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(path, color.opacity(0.16));
                }

                let mut stroke = PathBuilder::stroke(stroke_w);
                stroke.move_to(first_pt);
                for (i, &raw) in values.iter().enumerate().skip(1) {
                    stroke.line_to(sample_pt(i, raw));
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full();

        refine_style(root.child(plot), &self.style)
    }
}

/// Executive `shadcn/ui` v4 KPI metric card with optional trend pill and [`Sparkline`].
#[derive(IntoElement)]
pub struct Statistic {
    id: ElementId,
    label: SharedString,
    value: SharedString,
    prefix: Option<SharedString>,
    suffix: Option<SharedString>,
    delta_label: Option<SharedString>,
    trend: TrendDirection,
    sparkline: Option<Sparkline>,
    footer_note: Option<SharedString>,
    style: StyleRefinement,
}

impl Statistic {
    #[track_caller]
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        let loc = core::panic::Location::caller();
        let auto_id = SharedString::from(format!("stat:{}:{}:{}", loc.file(), loc.line(), loc.column()));
        Self {
            id: ElementId::Name(auto_id), label: label.into(), value: value.into(),
            prefix: None, suffix: None, delta_label: None, trend: TrendDirection::Neutral,
            sparkline: None, footer_note: None, style: StyleRefinement::default(),
        }
    }
    pub fn id(mut self, id: impl Into<ElementId>) -> Self { self.id = id.into(); self }
    pub fn prefix(mut self, prefix: impl Into<SharedString>) -> Self { self.prefix = Some(prefix.into()); self }
    pub fn suffix(mut self, suffix: impl Into<SharedString>) -> Self { self.suffix = Some(suffix.into()); self }
    pub fn delta_label(mut self, label: impl Into<SharedString>) -> Self { self.delta_label = Some(label.into()); self }
    pub fn trend(mut self, trend: TrendDirection) -> Self { self.trend = trend; self }
    pub fn delta(mut self, label: impl Into<SharedString>, trend: TrendDirection) -> Self {
        self.delta_label = Some(label.into());
        self.trend = trend;
        self
    }
    pub fn sparkline(mut self, sparkline: Sparkline) -> Self { self.sparkline = Some(sparkline); self }
    pub fn footer_note(mut self, note: impl Into<SharedString>) -> Self { self.footer_note = Some(note.into()); self }
}

impl Styled for Statistic {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Statistic {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let pill = self.delta_label.map(|dl| {
            let (bg, fg, border, icon) = match self.trend {
                TrendDirection::Up => (theme.status_success_surface(), theme.status_success(), theme.status_success().opacity(0.28), Some(Lucide::TrendingUp)),
                TrendDirection::Down => (theme.destructive.opacity(0.14), theme.destructive, theme.destructive.opacity(0.28), Some(Lucide::TrendingDown)),
                TrendDirection::Neutral => (theme.muted, theme.muted_foreground, theme.border, None),
            };
            div().flex().items_center().flex_shrink_0().gap_1().px_2().py_0p5().rounded(theme.radius_sm())
                .border_1().border_color(border).bg(bg).text_xs().font_weight(FontWeight::MEDIUM).text_color(fg)
                .when_some(icon, |d, ic| d.child(Icon::new(ic).size(px(12.0)).color(fg)))
                .child(dl)
        });
        let val_row = div()
            .flex()
            .flex_shrink_0()
            .items_baseline()
            .gap_1()
            .min_w_0()
            .when_some(self.prefix, |d, p| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(p),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.card_foreground)
                    .child(self.value),
            )
            .when_some(self.suffix, |d, s| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(s),
                )
            });

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .p_5()
            .surface_card(&theme)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(self.label),
                    )
                    .when_some(pill, |d, p| d.child(p)),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_2()
                    .child(val_row)
                    .when_some(self.sparkline, |d, sp| d.child(sp)),
            )
            .when_some(self.footer_note, |d, note| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pt_1()
                        .border_t_1()
                        .border_color(theme.border.opacity(0.6))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(note),
                )
            });

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparkline_normalization_handles_flat_and_ranged_series() {
        assert!((normalize_sparkline_value(42.0, 42.0, 42.0) - 0.5).abs() < 1e-6);
        assert!((normalize_sparkline_value(15.0, 10.0, 20.0) - 0.5).abs() < 1e-6);
        assert!((normalize_sparkline_value(25.0, 10.0, 20.0) - 1.0).abs() < 1e-6);
    }
}
