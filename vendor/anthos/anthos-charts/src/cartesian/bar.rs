use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, Window};

use super::bar_vertical::render_vertical_bars;
use crate::{
    format_metric, nice_axis_ceil, render_floating_tooltip, render_static_legend, ChartDataPoint,
    ChartSeries, TooltipIndicator,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BarLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(IntoElement)]
pub struct BarChart {
    pub(super) id: ElementId,
    pub(super) categories: Vec<SharedString>,
    pub(super) series: Vec<ChartSeries>,
    pub(super) height: f32,
    pub(super) min_y_ceiling: f32,
    pub(super) stacked: bool,
    pub(super) layout: BarLayout,
    pub(super) show_y_axis: bool,
    pub(super) show_legend: bool,
    pub(super) indicator: TooltipIndicator,
}

impl BarChart {
    pub fn new(data: Vec<ChartDataPoint>) -> Self {
        let categories = data.iter().map(|d| d.label.clone()).collect();
        let values = data.into_iter().map(|d| d.value).collect();
        Self {
            id: "anthos_bar_chart".into(),
            categories,
            series: vec![ChartSeries::new("Value", values, 0)],
            height: 190.0,
            min_y_ceiling: 0.0,
            stacked: false,
            layout: BarLayout::Vertical,
            show_y_axis: true,
            show_legend: false,
            indicator: TooltipIndicator::Dot,
        }
    }

    pub fn multi(
        id: impl Into<ElementId>,
        categories: Vec<impl Into<SharedString>>,
        series: Vec<ChartSeries>,
    ) -> Self {
        Self {
            id: id.into(),
            categories: categories.into_iter().map(Into::into).collect(),
            series,
            height: 200.0,
            min_y_ceiling: 0.0,
            stacked: false,
            layout: BarLayout::Vertical,
            show_y_axis: true,
            show_legend: true,
            indicator: TooltipIndicator::Dot,
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(80.0);
        self
    }

    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn layout(mut self, layout: BarLayout) -> Self {
        self.layout = layout;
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

    pub fn min_y_ceiling(mut self, ceiling: f32) -> Self {
        if ceiling.is_finite() && ceiling > 0.0 {
            self.min_y_ceiling = ceiling;
        }
        self
    }
}

impl RenderOnce for BarChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_state =
            window.use_keyed_state(slot_id(&self.id, "hovered_cat"), cx, |_, _| None::<usize>);
        let hovered_idx = *hover_state.read(cx);

        let floating_tooltip = render_floating_tooltip(
            &self.categories,
            &self.series,
            hovered_idx,
            self.indicator,
            cx,
        );
        let static_legend =
            render_static_legend(&self.series, self.show_legend, self.indicator, cx);

        let n_cats = self.categories.len();
        let max_abs = if self.stacked {
            (0..n_cats)
                .map(|ci| {
                    self.series
                        .iter()
                        .map(|s| s.values.get(ci).copied().unwrap_or(0.0).abs())
                        .sum::<f32>()
                })
                .fold(1.0_f32, f32::max)
        } else {
            self.series
                .iter()
                .flat_map(|s| s.values.iter().map(|v| v.abs()))
                .fold(1.0_f32, f32::max)
        }
        .max(self.min_y_ceiling);
        let (ceil_val, nice_step) = nice_axis_ceil(max_abs);

        if self.layout == BarLayout::Horizontal {
            let mut rows = div().flex().flex_col().w_full().min_w_0().gap_2p5();
            for (ci, cat_label) in self.categories.into_iter().enumerate() {
                let is_hov = hovered_idx == Some(ci);
                let hov_cell = hover_state.clone();
                let row_id = child_id(&self.id, "hbar", ci);
                let val = self
                    .series
                    .first()
                    .and_then(|s| s.values.get(ci).copied())
                    .unwrap_or(0.0);
                let color_idx = self.series.first().map(|s| s.color_index).unwrap_or(ci);
                let bar_color = theme.chart[color_idx % 5];
                let pct = (val.abs() / ceil_val).clamp(0.03, 1.0);

                let row = div()
                    .id(row_id)
                    .flex()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .py_0p5()
                    .on_hover(move |entered, _win, app| {
                        hov_cell.update(app, |cur, app| {
                            let next = if *entered {
                                Some(ci)
                            } else if *cur == Some(ci) {
                                None
                            } else {
                                *cur
                            };
                            if *cur != next {
                                *cur = next;
                                app.notify();
                            }
                        });
                    })
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(if is_hov {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .child(cat_label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(22.0))
                            .rounded(theme.radius_xs())
                            .bg(theme.muted.opacity(0.4))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::DefiniteLength::Fraction(pct))
                                    .rounded(theme.radius_xs())
                                    .bg(if is_hov {
                                        bar_color
                                    } else {
                                        bar_color.opacity(0.88)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(44.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_xs()
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.foreground)
                            .child(format_metric(val)),
                    );
                rows = rows.child(row);
            }

            return div()
                .id(self.id)
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap_2p5()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .child(rows)
                        .children(floating_tooltip),
                )
                .children(static_legend);
        }

        render_vertical_bars(
            self,
            theme,
            hover_state,
            hovered_idx,
            floating_tooltip,
            static_legend,
            ceil_val,
            nice_step,
        )
    }
}
