use anthos_core::Theme;
use anthos_primitives::child_id;
use gpui::{div, prelude::*, px, AnyElement, Entity};

use super::bar::BarChart;
use crate::format_metric;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_vertical_bars(
    chart: BarChart,
    theme: Theme,
    hover_state: Entity<Option<usize>>,
    hovered_idx: Option<usize>,
    floating_tooltip: Option<AnyElement>,
    static_legend: Option<AnyElement>,
    ceil_val: f32,
    nice_step: f32,
) -> gpui::Stateful<gpui::Div> {
    let n_cats = chart.categories.len();
    let plot_h = chart.height;
    let y_axis = chart.show_y_axis.then(|| {
        div()
            .flex()
            .flex_col()
            .justify_between()
            .h(px(plot_h))
            .pr_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .font_family(theme.font_mono.clone())
            .children((0..=4).rev().map(|tick| {
                div()
                    .text_right()
                    .child(format_metric(nice_step * tick as f32))
            }))
    });

    let grid_overlay = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .justify_between()
        .children((0..=4).map(|idx| {
            div()
                .w_full()
                .h_px()
                .bg(if idx == 4 {
                    theme.border
                } else {
                    theme.border.opacity(0.50)
                })
        }));

    let num_series = chart.series.len().max(1);
    let dense = n_cats > 12;
    let mut bars_row = div()
        .relative()
        .flex()
        .items_end()
        .justify_between()
        .gap(if dense { px(2.0) } else { px(6.0) })
        .h(px(plot_h))
        .w_full()
        .px(if dense { px(2.0) } else { px(8.0) });

    for cat_idx in 0..n_cats {
        let is_hov = hovered_idx == Some(cat_idx);
        let hov_cell = hover_state.clone();
        let col_id = child_id(&chart.id, "cat", cat_idx);

        let mut group = div()
            .id(col_id)
            .flex_1()
            .h_full()
            .flex()
            .when(chart.stacked, |d| d.flex_col_reverse().items_center())
            .when(!chart.stacked, |d| d.items_end().justify_center().gap_1())
            .when(!dense, |d| d.px_1())
            .rounded_tl(theme.radius_sm())
            .rounded_tr(theme.radius_sm())
            .when(is_hov, |d| d.bg(theme.muted.opacity(0.5)))
            .on_hover(move |entered, _win, app| {
                hov_cell.update(app, |cur, app| {
                    let next = if *entered {
                        Some(cat_idx)
                    } else if *cur == Some(cat_idx) {
                        None
                    } else {
                        *cur
                    };
                    if *cur != next {
                        *cur = next;
                        app.notify();
                    }
                });
            });

        for (s_i, s) in chart.series.iter().enumerate() {
            let val = s.values.get(cat_idx).copied().unwrap_or(0.0);
            let ratio = (val.abs() / ceil_val).clamp(0.02, 1.0);
            let bar_h = (plot_h * ratio).max(3.0);
            let color = if val < 0.0 {
                theme.destructive
            } else {
                theme.chart[s.color_index % 5]
            };
            let max_bar_w = if chart.stacked {
                px(38.0)
            } else if num_series > 1 {
                px(22.0)
            } else {
                px(36.0)
            };
            let round_top = !chart.stacked || s_i + 1 == num_series;

            group = group.child(
                div()
                    .when(!chart.stacked, |d| d.flex_1().max_w(max_bar_w))
                    .when(chart.stacked, |d| d.w_full().max_w(max_bar_w))
                    .h(px(bar_h))
                    .when(round_top, |d| {
                        d.rounded_tl(theme.radius_xs())
                            .rounded_tr(theme.radius_xs())
                    })
                    .bg(if is_hov { color } else { color.opacity(0.90) }),
            );
        }

        bars_row = bars_row.child(group);
    }

    let plot_box = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(plot_h))
        .child(grid_overlay)
        .child(bars_row)
        .children(floating_tooltip);

    let chart_body = div()
        .flex()
        .items_stretch()
        .w_full()
        .min_w_0()
        .children(y_axis)
        .child(plot_box);

    let label_stride = if n_cats > 14 { (n_cats / 6).max(2) } else { 1 };
    let mut x_labels = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .when(chart.show_y_axis, |d| d.pl(px(36.0)))
        .px_2()
        .pt_1()
        .w_full();

    for (cat_idx, label) in chart.categories.into_iter().enumerate() {
        if label_stride > 1 && cat_idx % label_stride != 0 && cat_idx + 1 != n_cats {
            continue;
        }
        let is_hov = hovered_idx == Some(cat_idx);
        x_labels = x_labels.child(
            div()
                .when(label_stride == 1, |d| d.flex_1().text_center())
                .text_xs()
                .when(is_hov, |d| {
                    d.text_color(theme.foreground)
                        .font_weight(gpui::FontWeight::MEDIUM)
                })
                .when(!is_hov, |d| d.text_color(theme.muted_foreground))
                .child(label),
        );
    }

    div()
        .id(chart.id)
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .child(chart_body)
        .child(x_labels)
        .children(static_legend)
}
