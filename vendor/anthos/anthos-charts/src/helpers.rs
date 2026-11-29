use anthos_core::ActiveTheme;
use gpui::{div, point, prelude::*, px, AnyElement, App, Hsla, PathBuilder, Pixels, Point, SharedString};

use crate::{ChartSeries, CurveType, TooltipIndicator};

/// Round `max_val` up to a clean 4-tick axis ceiling (`1, 2, 2.5, 5, 10 × 10^n`).
pub fn nice_axis_ceil(max_val: f32) -> (f32, f32) {
    let clamped = max_val.abs().max(1.0);
    let raw_step = clamped / 4.0;
    let mag = 10.0_f32.powf(raw_step.log10().floor());
    let residual = raw_step / mag;
    let nice_mult = if residual <= 1.0 {
        1.0
    } else if residual <= 2.0 {
        2.0
    } else if residual <= 2.5 {
        2.5
    } else if residual <= 5.0 {
        5.0
    } else {
        10.0
    };
    let step = (nice_mult * mag).max(1.0);
    (step * 4.0, step)
}

/// Append a curve (`Monotone`, `Linear`, or `Step`) through `pts` onto `builder`
/// (assuming `builder.move_to(pts[0])` has already been called).
pub(crate) fn trace_curve_through(builder: &mut PathBuilder, pts: &[Point<Pixels>], curve: CurveType) {
    if pts.len() < 2 {
        return;
    }
    match curve {
        CurveType::Linear => {
            for &p in &pts[1..] {
                builder.line_to(p);
            }
        }
        CurveType::Step => {
            for pair in pts.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let mid_x = point((a.x + b.x) * 0.5, a.y);
                let mid_y = point((a.x + b.x) * 0.5, b.y);
                builder.line_to(mid_x);
                builder.line_to(mid_y);
                builder.line_to(b);
            }
        }
        CurveType::Monotone => {
            let n = pts.len();
            if n == 2 {
                builder.line_to(pts[1]);
                return;
            }
            let xs: Vec<f32> = pts.iter().map(|p| f32::from(p.x)).collect();
            let ys: Vec<f32> = pts.iter().map(|p| f32::from(p.y)).collect();

            let mut dxs = Vec::with_capacity(n - 1);
            let mut dys = Vec::with_capacity(n - 1);
            let mut slopes = Vec::with_capacity(n - 1);
            for i in 0..n - 1 {
                let dx = (xs[i + 1] - xs[i]).max(0.001);
                let dy = ys[i + 1] - ys[i];
                dxs.push(dx);
                dys.push(dy);
                slopes.push(dy / dx);
            }

            let mut tangents = vec![0.0_f32; n];
            tangents[0] = slopes[0];
            tangents[n - 1] = slopes[n - 2];
            for i in 1..n - 1 {
                if slopes[i - 1] * slopes[i] <= 0.0 {
                    tangents[i] = 0.0;
                } else {
                    tangents[i] = (slopes[i - 1] + slopes[i]) * 0.5;
                }
            }
            for i in 0..n - 1 {
                if slopes[i].abs() < 1e-5 {
                    tangents[i] = 0.0;
                    tangents[i + 1] = 0.0;
                } else {
                    let a = tangents[i] / slopes[i];
                    let b = tangents[i + 1] / slopes[i];
                    let h = a.hypot(b);
                    if h > 3.0 {
                        let scale = 3.0 / h;
                        tangents[i] = scale * a * slopes[i];
                        tangents[i + 1] = scale * b * slopes[i];
                    }
                }
            }

            for i in 0..n - 1 {
                let h = dxs[i] / 3.0;
                let ctrl1 = point(px(xs[i] + h), px(ys[i] + tangents[i] * h));
                let ctrl2 = point(px(xs[i + 1] - h), px(ys[i + 1] - tangents[i + 1] * h));
                builder.cubic_bezier_to(pts[i + 1], ctrl1, ctrl2);
            }
        }
    }
}

/// Zero-reflow floating tooltip card (`shadcn/ui` `ChartTooltipContent` equivalent).
///
/// Mounted `absolute()` inside a fixed-height `relative()` plot container with no `.id()` or
/// mouse listeners (zero hitbox / pointer-transparent), so hovering a chart NEVER alters outer
/// layout dimensions or steals pointer events from hit columns.
pub(crate) fn render_floating_tooltip(
    categories: &[SharedString],
    series: &[ChartSeries],
    hovered_idx: Option<usize>,
    indicator: TooltipIndicator,
    cx: &App,
) -> Option<AnyElement> {
    let idx = hovered_idx.filter(|&i| i < categories.len())?;
    let theme = cx.theme();
    let cat_label = categories[idx].clone();
    let n_cats = categories.len();
    // Place on the opposite half of the plot from the active point/bar so the tooltip never obscures it.
    let place_left = n_cats > 1 && idx * 2 >= n_cats;

    Some(
        div()
            .absolute()
            .top_2()
            .when(place_left, |d| d.left_3())
            .when(!place_left, |d| d.right_3())
            .min_w(px(148.0))
            .px_3()
            .py_2()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover.opacity(0.96))
            .shadow_md()
            .flex()
            .flex_col()
            .gap_1p5()
            .text_xs()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.popover_foreground)
                    .child(cat_label),
            )
            .child(
                div().flex().flex_col().gap_1().children(series.iter().map(|s| {
                    let val = s.values.get(idx).copied().unwrap_or(0.0);
                    let swatch = theme.chart[s.color_index % 5];
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(render_swatch(swatch, indicator))
                                .child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(s.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(theme.font_mono.clone())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.popover_foreground)
                                .child(format_metric(val)),
                        )
                })),
            )
            .into_any_element(),
    )
}

/// Fixed-height static bottom legend (`ChartLegendContent` equivalent) that never mutates on hover.
pub(crate) fn render_static_legend(
    series: &[ChartSeries],
    show_legend: bool,
    indicator: TooltipIndicator,
    cx: &App,
) -> Option<AnyElement> {
    if !show_legend && series.len() <= 1 {
        return None;
    }
    let theme = cx.theme();
    Some(
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(20.0))
            .gap_4()
            .text_xs()
            .children(series.iter().map(|s| {
                let swatch = theme.chart[s.color_index % 5];
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(render_swatch(swatch, indicator))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(s.name.clone()),
                    )
            }))
            .into_any_element(),
    )
}

fn render_swatch(color: Hsla, indicator: TooltipIndicator) -> AnyElement {
    match indicator {
        TooltipIndicator::Dot => div().size(px(8.0)).rounded_xs().bg(color).into_any_element(),
        TooltipIndicator::Line => div()
            .w(px(3.0))
            .h(px(12.0))
            .rounded_full()
            .bg(color)
            .into_any_element(),
        TooltipIndicator::Dashed => div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(div().w(px(3.0)).h(px(5.0)).rounded_full().bg(color))
            .child(div().w(px(3.0)).h(px(5.0)).rounded_full().bg(color))
            .into_any_element(),
    }
}

pub(crate) fn format_metric(v: f32) -> String {
    if v.abs() >= 1000.0 {
        let whole = v.round() as i64;
        let sign = if whole < 0 { "-" } else { "" };
        let abs = whole.unsigned_abs();
        format!("{sign}{},{:03}", abs / 1000, abs % 1000)
    } else if (v - v.round()).abs() > 0.05 {
        format!("{v:.1}")
    } else {
        format!("{:.0}", v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_axis_ceil_rounds_to_clean_multiples() {
        let (ceil, step) = nice_axis_ceil(305.0);
        assert_eq!(ceil, 400.0);
        assert_eq!(step, 100.0);

        let (ceil2, step2) = nice_axis_ceil(47.0);
        assert_eq!(ceil2, 80.0);
        assert_eq!(step2, 20.0);
    }

    #[test]
    fn formats_thousands_with_separator() {
        assert_eq!(format_metric(1248.0), "1,248");
        assert_eq!(format_metric(186.0), "186");
    }
}
