//! Matrix & Statistical Distribution Charts: [`Heatmap`] and [`BoxPlot`].

mod heatmap;

pub use heatmap::Heatmap;

use anthos_core::ActiveTheme;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, FontWeight,
    IntoElement, Pixels, RenderOnce, SharedString, Window,
};

// ---------------------------------------------------------------------------
// BoxPlot
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct BoxPlotGroup {
    pub label: SharedString,
    pub min: f32,
    pub q1: f32,
    pub median: f32,
    pub q3: f32,
    pub max: f32,
    pub outliers: Vec<f32>,
    pub color_index: usize,
}

impl BoxPlotGroup {
    pub fn new(
        label: impl Into<SharedString>,
        min: f32,
        q1: f32,
        median: f32,
        q3: f32,
        max: f32,
        color_index: usize,
    ) -> Self {
        Self {
            label: label.into(),
            min,
            q1,
            median,
            q3,
            max,
            outliers: Vec::new(),
            color_index,
        }
    }

    pub fn from_samples(
        label: impl Into<SharedString>,
        samples: &[f32],
        color_index: usize,
    ) -> Self {
        let (min, q1, median, q3, max) = compute_five_number_summary(samples);
        Self::new(label, min, q1, median, q3, max, color_index)
    }

    pub fn outliers(mut self, pts: impl IntoIterator<Item = f32>) -> Self {
        self.outliers = pts.into_iter().collect();
        self
    }
}

/// Compute `(min, q1, median, q3, max)` from an arbitrary sample slice.
pub fn compute_five_number_summary(samples: &[f32]) -> (f32, f32, f32, f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let mut sorted: Vec<f32> = samples.iter().copied().filter(|x| x.is_finite()).collect();
    if sorted.is_empty() {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pct = |p: f32| -> f32 {
        let idx = p * (sorted.len().saturating_sub(1) as f32);
        let lo = idx.floor() as usize;
        let hi = idx.ceil() as usize;
        let frac = idx - (lo as f32);
        sorted[lo] + (sorted[hi] - sorted[lo]) * frac
    };
    (sorted[0], pct(0.25), pct(0.50), pct(0.75), *sorted.last().unwrap())
}

#[derive(IntoElement)]
pub struct BoxPlot {
    id: ElementId,
    groups: Vec<BoxPlotGroup>,
    height: f32,
}

impl BoxPlot {
    pub fn new(id: impl Into<ElementId>, groups: impl IntoIterator<Item = BoxPlotGroup>) -> Self {
        Self {
            id: id.into(),
            groups: groups.into_iter().collect(),
            height: 210.0,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(120.0);
        self
    }
}

impl RenderOnce for BoxPlot {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for g in &self.groups {
            lo = lo.min(g.min);
            hi = hi.max(g.max);
            for &o in &g.outliers {
                lo = lo.min(o);
                hi = hi.max(o);
            }
        }
        if !lo.is_finite() {
            lo = 0.0;
            hi = 100.0;
        }
        let pad = ((hi - lo) * 0.08).max(1.0);
        let y_min = lo - pad;
        let y_max = hi + pad;
        let y_span = (y_max - y_min).max(1e-3);

        let labels: Vec<SharedString> = self.groups.iter().map(|g| g.label.clone()).collect();
        let groups_paint = self.groups;

        let mut x_axis = div().w_full().min_w_0().flex().items_center();
        for lbl in labels {
            x_axis = x_axis.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(lbl),
            );
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .h(px(self.height))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b: Bounds<Pixels>, _, win, app| {
                                let t = app.theme();
                                let w = f32::from(b.size.width);
                                let h = f32::from(b.size.height);
                                let ox = f32::from(b.origin.x);
                                let oy = f32::from(b.origin.y);
                                let map_y = |v: f32| -> f32 {
                                    oy + h - ((v - y_min) / y_span).clamp(0.0, 1.0) * h
                                };

                                // 4 horizontal gridlines
                                for step in 0..=4 {
                                    let gy = oy + (step as f32 / 4.0) * h;
                                    win.paint_quad(fill(
                                        Bounds::new(point(px(ox), px(gy)), size(px(w), px(1.0))),
                                        t.border.opacity(0.45),
                                    ));
                                }

                                let n = groups_paint.len().max(1) as f32;
                                let col_w = w / n;
                                let box_w = (col_w * 0.42).clamp(16.0, 52.0);

                                for (idx, g) in groups_paint.iter().enumerate() {
                                    let cx_x = ox + (idx as f32 + 0.5) * col_w;
                                    let color = t.chart[g.color_index % 5];
                                    let y_hi = map_y(g.max);
                                    let y_q3 = map_y(g.q3);
                                    let y_med = map_y(g.median);
                                    let y_q1 = map_y(g.q1);
                                    let y_lo = map_y(g.min);

                                    // Whisker stem + caps
                                    win.paint_quad(fill(
                                        Bounds::new(
                                            point(px(cx_x - 0.75), px(y_hi)),
                                            size(px(1.5), px((y_lo - y_hi).max(1.0))),
                                        ),
                                        color.opacity(0.75),
                                    ));
                                    let cap_w = box_w * 0.55;
                                    for cap_y in [y_hi, y_lo] {
                                        win.paint_quad(fill(
                                            Bounds::new(
                                                point(px(cx_x - cap_w * 0.5), px(cap_y)),
                                                size(px(cap_w), px(1.5)),
                                            ),
                                            color,
                                        ));
                                    }

                                    // IQR Box
                                    let box_h = (y_q1 - y_q3).max(3.0);
                                    let r = px((3.0_f32).min(box_h * 0.5));
                                    win.paint_quad(gpui::quad(
                                        Bounds::new(
                                            point(px(cx_x - box_w * 0.5), px(y_q3)),
                                            size(px(box_w), px(box_h)),
                                        ),
                                        Corners::all(r),
                                        color.opacity(0.24),
                                        gpui::Edges::all(px(1.5)),
                                        color,
                                        gpui::BorderStyle::Solid,
                                    ));

                                    // Median line
                                    win.paint_quad(fill(
                                        Bounds::new(
                                            point(px(cx_x - box_w * 0.5), px(y_med - 1.0)),
                                            size(px(box_w), px(2.0)),
                                        ),
                                        t.foreground,
                                    ));

                                    // Outliers
                                    for &out_v in &g.outliers {
                                        let oy_pt = map_y(out_v);
                                        win.paint_quad(
                                            fill(
                                                Bounds::new(
                                                    point(px(cx_x - 3.0), px(oy_pt - 3.0)),
                                                    size(px(6.0), px(6.0)),
                                                ),
                                                t.destructive,
                                            )
                                            .corner_radii(Corners::all(px(3.0))),
                                        );
                                    }
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(x_axis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_number_summary_computes_exact_quartiles() {
        let (min, q1, med, q3, max) = compute_five_number_summary(&[10.0, 20.0, 30.0, 40.0, 50.0]);
        assert_eq!((min, q1, med, q3, max), (10.0, 20.0, 30.0, 40.0, 50.0));
    }
}
