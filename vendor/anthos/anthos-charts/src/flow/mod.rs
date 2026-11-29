//! Cumulative Bridge, Conversion & Schedule Charts: [`WaterfallChart`], [`FunnelChart`], and [`GanttChart`].

mod funnel;
mod gantt;

pub use funnel::{FunnelChart, FunnelStage};
pub use gantt::{GanttChart, GanttTask};

use anthos_core::ActiveTheme;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, FontWeight,
    IntoElement, Pixels, RenderOnce, SharedString, Window,
};

use crate::format_metric;

// ---------------------------------------------------------------------------
// WaterfallChart
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct WaterfallStep {
    pub label: SharedString,
    pub delta: f32,
    pub is_total: bool,
}

impl WaterfallStep {
    pub fn delta(label: impl Into<SharedString>, delta: f32) -> Self {
        Self {
            label: label.into(),
            delta,
            is_total: false,
        }
    }

    pub fn total(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            delta: 0.0,
            is_total: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterfallBarGeom {
    pub start: f32,
    pub end: f32,
    pub is_total: bool,
}

pub fn compute_waterfall_bars(steps: &[WaterfallStep]) -> Vec<WaterfallBarGeom> {
    let mut running = 0.0_f32;
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        if step.is_total {
            out.push(WaterfallBarGeom {
                start: 0.0,
                end: running,
                is_total: true,
            });
        } else {
            let start = running;
            running += step.delta;
            out.push(WaterfallBarGeom {
                start,
                end: running,
                is_total: false,
            });
        }
    }
    out
}

#[derive(IntoElement)]
pub struct WaterfallChart {
    id: ElementId,
    steps: Vec<WaterfallStep>,
    height: f32,
}

impl WaterfallChart {
    pub fn new(id: impl Into<ElementId>, steps: Vec<WaterfallStep>) -> Self {
        Self {
            id: id.into(),
            steps,
            height: 220.0,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.clamp(120.0, 560.0);
        self
    }
}

impl RenderOnce for WaterfallChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bars = compute_waterfall_bars(&self.steps);
        let steps = self.steps;
        let h_px = self.height;

        let bars_paint = bars.clone();
        let theme_paint = theme.clone();

        let plot = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                if bars_paint.is_empty() {
                    return;
                }
                let w = f32::from(bounds.size.width).max(40.0);
                let h = f32::from(bounds.size.height).max(40.0);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                let mut min_v = 0.0_f32;
                let mut max_v = 1.0_f32;
                for b in &bars_paint {
                    min_v = min_v.min(b.start).min(b.end);
                    max_v = max_v.max(b.start).max(b.end);
                }
                let span = (max_v - min_v).max(1.0);
                let pad_y = 10.0_f32;
                let plot_h = (h - pad_y * 2.0).max(20.0);
                let map_y = |v: f32| -> f32 { oy + pad_y + (1.0 - (v - min_v) / span) * plot_h };

                let zero_y = map_y(0.0);
                window.paint_quad(fill(
                    Bounds::new(point(px(ox), px(zero_y)), size(px(w), px(1.0))),
                    theme_paint.border,
                ));

                let n = bars_paint.len();
                let slot_w = w / n as f32;
                let bar_w = (slot_w * 0.62).clamp(8.0, 56.0);

                for (i, b) in bars_paint.iter().enumerate() {
                    let cx_x = ox + (i as f32 + 0.5) * slot_w;
                    let bx = cx_x - bar_w * 0.5;
                    let y0 = map_y(b.start);
                    let y1 = map_y(b.end);
                    let top = y0.min(y1);
                    let bh = (y0 - y1).abs().max(3.0);

                    let color = if b.is_total {
                        theme_paint.primary
                    } else if b.end >= b.start {
                        theme_paint.status_success()
                    } else {
                        theme_paint.destructive
                    };
                    let r = 4.0_f32.min(bar_w * 0.5).min(bh * 0.5);
                    window.paint_quad(
                        fill(Bounds::new(point(px(bx), px(top)), size(px(bar_w), px(bh))), color)
                            .corner_radii(Corners::all(px(r))),
                    );

                    if i + 1 < n {
                        let next_bx = ox + ((i + 1) as f32 + 0.5) * slot_w - bar_w * 0.5;
                        let conn_w = (next_bx - (bx + bar_w)).max(1.0);
                        window.paint_quad(fill(
                            Bounds::new(point(px(bx + bar_w), px(y1)), size(px(conn_w), px(1.0))),
                            theme_paint.muted_foreground.opacity(0.45),
                        ));
                    }
                }
            },
        )
        .w_full()
        .h(px(h_px));

        let mut labels_row = div().w_full().min_w_0().flex().items_start().gap_1();
        for (step, geom) in steps.iter().zip(bars.iter()) {
            let val = if step.is_total { geom.end } else { step.delta };
            let prefix = if !step.is_total && val > 0.0 { "+" } else { "" };
            labels_row = labels_row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_0p5()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(step.label.clone()),
                    )
                    .child(
                        div()
                            .font_family(theme.font_mono.clone())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(format!("{prefix}{}", format_metric(val))),
                    ),
            );
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(plot)
            .child(labels_row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waterfall_computes_running_bridge_and_totals() {
        let steps = vec![
            WaterfallStep::delta("MRR Start", 120.0),
            WaterfallStep::delta("Expansion", 45.0),
            WaterfallStep::delta("Churn", -15.0),
            WaterfallStep::total("MRR End"),
        ];
        let bars = compute_waterfall_bars(&steps);
        assert_eq!(bars.len(), 4);
        assert_eq!((bars[0].start, bars[0].end), (0.0, 120.0));
        assert_eq!((bars[1].start, bars[1].end), (120.0, 165.0));
        assert_eq!((bars[2].start, bars[2].end), (165.0, 150.0));
        assert_eq!(
            (bars[3].start, bars[3].end, bars[3].is_total),
            (0.0, 150.0, true)
        );
    }
}
