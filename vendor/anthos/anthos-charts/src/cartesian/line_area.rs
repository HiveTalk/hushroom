use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, size, App,
    Bounds, Corners, ElementId, PathBuilder, Pixels, Point, SharedString, Window,
};

use crate::{
    format_metric, nice_axis_ceil, render_floating_tooltip, render_static_legend,
    trace_curve_through, ChartSeries, CurveType, TooltipIndicator,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_line_or_area(
    id: ElementId,
    categories: Vec<SharedString>,
    series: Vec<ChartSeries>,
    curve: CurveType,
    fill_area: bool,
    stacked: bool,
    gradient: bool,
    show_dots: bool,
    dashed: bool,
    show_y_axis: bool,
    show_legend: bool,
    indicator: TooltipIndicator,
    plot_h: f32,
    min_y_ceiling: f32,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme().clone();
    let hover_state =
        window.use_keyed_state(slot_id(&id, "hovered_cat"), cx, |_, _| None::<usize>);
    let hovered_idx = *hover_state.read(cx);

    let n_cats = categories.len().max(1);
    let max_val = if stacked {
        (0..n_cats)
            .map(|ci| {
                series
                    .iter()
                    .map(|s| s.values.get(ci).copied().unwrap_or(0.0).max(0.0))
                    .sum::<f32>()
            })
            .fold(1.0_f32, f32::max)
    } else {
        series
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .fold(1.0_f32, f32::max)
    }
    .max(min_y_ceiling);
    let (ceil_val, nice_step) = nice_axis_ceil(max_val);

    let floating_tooltip =
        render_floating_tooltip(&categories, &series, hovered_idx, indicator, cx);
    let static_legend = render_static_legend(&series, show_legend, indicator, cx);

    let y_axis = show_y_axis.then(|| {
        div()
            .flex()
            .flex_col()
            .justify_between()
            .h(px(plot_h))
            .pr_2p5()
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
                    theme.border.opacity(0.45)
                })
        }));

    // Paint GPU paths via canvas
    let series_for_paint = series.clone();
    let theme_for_paint = theme.clone();
    let vector_canvas = canvas(
        move |bounds: Bounds<Pixels>, _window, _cx| bounds,
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w <= 4.0 || h <= 4.0 || n_cats == 0 {
                return;
            }
            let pad_x = 8.0_f32;
            let usable_w = (w - pad_x * 2.0).max(1.0);
            let x_for = |ci: usize| -> Pixels {
                if n_cats == 1 {
                    bounds.origin.x + px(w * 0.5)
                } else {
                    bounds.origin.x + px(pad_x + usable_w * (ci as f32 / (n_cats - 1) as f32))
                }
            };
            let y_for = |val: f32| -> Pixels {
                let ratio = (val / ceil_val).clamp(0.0, 1.0);
                bounds.origin.y + px((h - 2.0) * (1.0 - ratio) + 1.0)
            };
            let baseline_y = bounds.origin.y + px(h - 1.0);

            // Hover crosshair vertical guide line
            if let Some(hi) = hovered_idx.filter(|&i| i < n_cats) {
                let hx = x_for(hi);
                let mut guide = PathBuilder::stroke(px(1.0)).dash_array(&[px(3.0), px(3.0)]);
                guide.move_to(point(hx, bounds.origin.y));
                guide.line_to(point(hx, baseline_y));
                if let Ok(path) = guide.build() {
                    window.paint_path(path, theme_for_paint.muted_foreground.opacity(0.55));
                }
            }

            let mut cumulative = vec![0.0_f32; n_cats];
            let mut stacked_tops: Vec<(usize, Vec<Point<Pixels>>)> = Vec::new();

            for (s_idx, s) in series_for_paint.iter().enumerate() {
                let active_cats = if stacked {
                    n_cats
                } else {
                    s.values.len().min(n_cats)
                };
                let pts: Vec<Point<Pixels>> = (0..active_cats)
                    .map(|ci| {
                        let raw = s.values.get(ci).copied().unwrap_or(0.0).max(0.0);
                        let top = if stacked {
                            cumulative[ci] += raw;
                            cumulative[ci]
                        } else {
                            raw
                        };
                        point(x_for(ci), y_for(top))
                    })
                    .collect();
                stacked_tops.push((s_idx, pts));
            }

            // Paint areas back-to-front (reverse order when stacked so lower series sit cleanly in front)
            let draw_order: Vec<usize> = if stacked {
                (0..stacked_tops.len()).rev().collect()
            } else {
                (0..stacked_tops.len()).collect()
            };

            for idx in draw_order {
                let (s_idx, ref pts) = stacked_tops[idx];
                if pts.is_empty() {
                    continue;
                }
                let color = theme_for_paint.chart[series_for_paint[s_idx].color_index % 5];

                if fill_area && pts.len() >= 2 {
                    let mut area = PathBuilder::fill();
                    area.move_to(point(pts[0].x, baseline_y));
                    area.line_to(pts[0]);
                    trace_curve_through(&mut area, pts, curve);
                    area.line_to(point(pts[pts.len() - 1].x, baseline_y));
                    area.close();
                    if let Ok(path) = area.build() {
                        let (top_alpha, bot_alpha) = if gradient {
                            (if stacked { 0.56 } else { 0.46 }, 0.04)
                        } else {
                            (0.28, 0.08)
                        };
                        let bg = linear_gradient(
                            180.0,
                            linear_color_stop(color.opacity(top_alpha), 0.0),
                            linear_color_stop(color.opacity(bot_alpha), 1.0),
                        );
                        window.paint_path(path, bg);
                    }
                }

                if pts.len() >= 2 {
                    let mut stroke_builder = PathBuilder::stroke(px(2.0));
                    if dashed && s_idx % 2 == 1 {
                        stroke_builder = stroke_builder.dash_array(&[px(5.0), px(4.0)]);
                    } else if dashed && series_for_paint.len() == 1 {
                        stroke_builder = stroke_builder.dash_array(&[px(5.0), px(4.0)]);
                    }
                    stroke_builder.move_to(pts[0]);
                    trace_curve_through(&mut stroke_builder, pts, curve);
                    if let Ok(path) = stroke_builder.build() {
                        window.paint_path(path, color);
                    }
                }

                // Dots (always shown when configured, on single initial streaming point, or on hovered column)
                for (ci, &pt) in pts.iter().enumerate() {
                    let is_active = hovered_idx == Some(ci);
                    if show_dots || is_active || pts.len() == 1 {
                        let outer_r = if is_active { px(5.0) } else { px(3.5) };
                        let inner_r = if is_active { px(3.0) } else { px(2.0) };
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(pt.x - outer_r, pt.y - outer_r),
                                    size(outer_r * 2.0, outer_r * 2.0),
                                ),
                                theme_for_paint.card,
                            )
                            .corner_radii(Corners::all(outer_r)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(pt.x - inner_r, pt.y - inner_r),
                                    size(inner_r * 2.0, inner_r * 2.0),
                                ),
                                color,
                            )
                            .corner_radii(Corners::all(inner_r)),
                        );
                    }
                }
            }
        },
    )
    .size_full();

    // Transparent hit-test columns over plot box for instant hover readouts
    let mut hit_columns = div().absolute().inset_0().flex().w_full().h_full();
    for ci in 0..n_cats {
        let hov_cell = hover_state.clone();
        let hit_id = child_id(&id, "area_hit", ci);
        hit_columns = hit_columns.child(
            div()
                .id(hit_id)
                .flex_1()
                .h_full()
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
                }),
        );
    }

    let plot_box = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(plot_h))
        .child(grid_overlay)
        .child(div().absolute().inset_0().child(vector_canvas))
        .child(hit_columns)
        .children(floating_tooltip);

    let chart_body = div()
        .flex()
        .items_stretch()
        .w_full()
        .min_w_0()
        .children(y_axis)
        .child(plot_box);

    // X-axis labels (automatically thin out when > 10 points so 30/90-day series never collide)
    let stride = if n_cats > 14 { (n_cats / 6).max(2) } else { 1 };
    let mut x_labels = div()
        .flex()
        .items_center()
        .justify_between()
        .when(show_y_axis, |d| d.pl(px(36.0)))
        .pt_1()
        .w_full();

    for (ci, label) in categories.into_iter().enumerate() {
        if stride > 1 && ci % stride != 0 && ci + 1 != n_cats {
            continue;
        }
        let is_hov = hovered_idx == Some(ci);
        x_labels = x_labels.child(
            div()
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
        .id(id)
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .child(chart_body)
        .child(x_labels)
        .children(static_legend)
}
