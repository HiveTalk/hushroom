use anthos_core::ActiveTheme;
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ElementId, IntoElement, PathBuilder, Pixels,
    RenderOnce, SharedString, Window,
};

#[derive(Clone, Debug)]
pub struct FunnelStage {
    pub label: SharedString,
    pub value: f32,
    pub color_index: usize,
}

impl FunnelStage {
    pub fn new(label: impl Into<SharedString>, value: f32, color_index: usize) -> Self {
        Self {
            label: label.into(),
            value: value.max(0.0),
            color_index,
        }
    }
}

#[derive(IntoElement)]
pub struct FunnelChart {
    id: ElementId,
    stages: Vec<FunnelStage>,
    height: f32,
}

impl FunnelChart {
    pub fn new(id: impl Into<ElementId>, stages: Vec<FunnelStage>) -> Self {
        Self {
            id: id.into(),
            stages,
            height: 220.0,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.clamp(120.0, 560.0);
        self
    }
}

impl RenderOnce for FunnelChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let stages = self.stages;
        let h_px = self.height;
        let top_val = stages.first().map(|s| s.value).unwrap_or(1.0).max(1.0);

        let stages_paint = stages.clone();
        let theme_paint = theme.clone();

        let funnel_canvas = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                if stages_paint.is_empty() {
                    return;
                }
                let w = f32::from(bounds.size.width).max(40.0);
                let h = f32::from(bounds.size.height).max(40.0);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                let n = stages_paint.len();
                let gap = 4.0_f32;
                let stage_h = ((h - gap * (n.saturating_sub(1) as f32)) / n as f32).max(8.0);
                let cx_mid = ox + w * 0.5;

                for (i, st) in stages_paint.iter().enumerate() {
                    let top_ratio = (st.value / top_val).clamp(0.12, 1.0);
                    let next_val = stages_paint
                        .get(i + 1)
                        .map(|s| s.value)
                        .unwrap_or(st.value * 0.85);
                    let bot_ratio = (next_val / top_val).clamp(0.10, top_ratio);

                    let half_top = w * top_ratio * 0.5;
                    let half_bot = w * bot_ratio * 0.5;
                    let y0 = oy + i as f32 * (stage_h + gap);
                    let y1 = y0 + stage_h;

                    let mut poly = PathBuilder::fill();
                    poly.move_to(point(px(cx_mid - half_top), px(y0)));
                    poly.line_to(point(px(cx_mid + half_top), px(y0)));
                    poly.line_to(point(px(cx_mid + half_bot), px(y1)));
                    poly.line_to(point(px(cx_mid - half_bot), px(y1)));
                    poly.close();

                    let color = theme_paint.chart[st.color_index % 5];
                    if let Ok(built) = poly.build() {
                        window.paint_path(built, color.opacity(0.88));
                    }
                }
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(h_px));

        let mut side_legend = div()
            .w(px(164.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_around()
            .gap_1p5();
        for st in &stages {
            let pct = ((st.value / top_val) * 100.0).round() as u32;
            let swatch = theme.chart[st.color_index % 5];
            side_legend = side_legend.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(8.0)).rounded_xs().bg(swatch))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme.foreground)
                                    .child(st.label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.muted_foreground)
                            .child(format!("{pct}%")),
                    ),
            );
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_4()
            .child(funnel_canvas)
            .child(side_legend)
    }
}
