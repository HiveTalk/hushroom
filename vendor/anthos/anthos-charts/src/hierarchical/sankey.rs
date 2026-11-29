use anthos_core::ActiveTheme;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, IntoElement,
    PathBuilder, Pixels, RenderOnce, SharedString, Window,
};

use crate::format_metric;

#[derive(Clone, Debug)]
pub struct SankeyNode {
    pub label: SharedString,
    pub stage: usize,
    pub color_index: usize,
}

impl SankeyNode {
    pub fn new(label: impl Into<SharedString>, stage: usize, color_index: usize) -> Self {
        Self {
            label: label.into(),
            stage,
            color_index,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SankeyLink {
    pub source: usize,
    pub target: usize,
    pub value: f32,
}

impl SankeyLink {
    pub fn new(source: usize, target: usize, value: f32) -> Self {
        Self {
            source,
            target,
            value: value.max(0.0),
        }
    }
}

#[derive(IntoElement)]
pub struct SankeyChart {
    id: ElementId,
    nodes: Vec<SankeyNode>,
    links: Vec<SankeyLink>,
    height: f32,
}

impl SankeyChart {
    pub fn new(id: impl Into<ElementId>, nodes: Vec<SankeyNode>, links: Vec<SankeyLink>) -> Self {
        Self {
            id: id.into(),
            nodes,
            links,
            height: 240.0,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.clamp(140.0, 640.0);
        self
    }
}

impl RenderOnce for SankeyChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let nodes = self.nodes;
        let links = self.links;
        let h_px = self.height;

        let max_stage = nodes.iter().map(|n| n.stage).max().unwrap_or(0);
        let n_stages = (max_stage + 1).max(2);

        let mut node_totals = vec![0.0_f32; nodes.len()];
        for (idx, _) in nodes.iter().enumerate() {
            let out_sum: f32 = links.iter().filter(|l| l.source == idx).map(|l| l.value).sum();
            let in_sum: f32 = links.iter().filter(|l| l.target == idx).map(|l| l.value).sum();
            node_totals[idx] = out_sum.max(in_sum).max(1.0);
        }

        let nodes_paint = nodes.clone();
        let links_paint = links.clone();
        let totals_paint = node_totals.clone();
        let theme_paint = theme.clone();

        let plot = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                if nodes_paint.is_empty() {
                    return;
                }
                let w = f32::from(bounds.size.width).max(40.0);
                let h = f32::from(bounds.size.height).max(40.0);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                let bar_w = 14.0_f32;
                let pad_y = 10.0_f32;
                let avail_h = (h - pad_y * 2.0).max(20.0);

                let mut stage_max_sum = 1.0_f32;
                for st in 0..n_stages {
                    let s_sum: f32 = nodes_paint
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| n.stage == st)
                        .map(|(i, _)| totals_paint[i])
                        .sum();
                    stage_max_sum = stage_max_sum.max(s_sum);
                }

                let mut node_geom = vec![(0.0_f32, 0.0_f32, 0.0_f32); nodes_paint.len()];
                for st in 0..n_stages {
                    let stage_indices: Vec<usize> = nodes_paint
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| n.stage == st)
                        .map(|(i, _)| i)
                        .collect();
                    if stage_indices.is_empty() {
                        continue;
                    }
                    let gap = 10.0_f32;
                    let usable =
                        (avail_h - gap * (stage_indices.len().saturating_sub(1) as f32)).max(16.0);
                    let x = ox + (st as f32 / (n_stages - 1) as f32) * (w - bar_w);
                    let mut cursor_y = oy + pad_y;
                    for &ni in &stage_indices {
                        let nh = (totals_paint[ni] / stage_max_sum * usable).max(8.0);
                        node_geom[ni] = (x, cursor_y, nh);
                        cursor_y += nh + gap;
                    }
                }

                let mut src_offsets = vec![0.0_f32; nodes_paint.len()];
                let mut dst_offsets = vec![0.0_f32; nodes_paint.len()];

                for link in &links_paint {
                    if link.source >= nodes_paint.len()
                        || link.target >= nodes_paint.len()
                        || link.value <= 0.0
                    {
                        continue;
                    }
                    let (sx, sy, sh) = node_geom[link.source];
                    let (tx, ty, th) = node_geom[link.target];
                    let s_thick = (link.value / totals_paint[link.source] * sh).max(2.0);
                    let t_thick = (link.value / totals_paint[link.target] * th).max(2.0);

                    let y0_top = sy + src_offsets[link.source];
                    let y0_bot = y0_top + s_thick;
                    src_offsets[link.source] += s_thick;

                    let y1_top = ty + dst_offsets[link.target];
                    let y1_bot = y1_top + t_thick;
                    dst_offsets[link.target] += t_thick;

                    let x0 = sx + bar_w;
                    let x1 = tx;
                    let mid_x = (x0 + x1) * 0.5;

                    let mut ribbon = PathBuilder::fill();
                    ribbon.move_to(point(px(x0), px(y0_top)));
                    ribbon.cubic_bezier_to(
                        point(px(x1), px(y1_top)),
                        point(px(mid_x), px(y0_top)),
                        point(px(mid_x), px(y1_top)),
                    );
                    ribbon.line_to(point(px(x1), px(y1_bot)));
                    ribbon.cubic_bezier_to(
                        point(px(x0), px(y0_bot)),
                        point(px(mid_x), px(y1_bot)),
                        point(px(mid_x), px(y0_bot)),
                    );
                    ribbon.close();

                    let color = theme_paint.chart[nodes_paint[link.source].color_index % 5];
                    if let Ok(built) = ribbon.build() {
                        window.paint_path(built, color.opacity(0.32));
                    }
                }

                for (ni, node) in nodes_paint.iter().enumerate() {
                    let (nx, ny, nh) = node_geom[ni];
                    let color = theme_paint.chart[node.color_index % 5];
                    let r = 3.0_f32.min(bar_w * 0.5).min(nh * 0.5);
                    window.paint_quad(
                        fill(Bounds::new(point(px(nx), px(ny)), size(px(bar_w), px(nh))), color)
                            .corner_radii(Corners::all(px(r))),
                    );
                }
            },
        )
        .w_full()
        .h(px(h_px));

        let mut summary = div().w_full().min_w_0().flex().flex_wrap().items_center().gap_3();
        for (idx, node) in nodes.iter().enumerate() {
            let swatch = theme.chart[node.color_index % 5];
            summary = summary.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .child(div().size(px(8.0)).rounded_xs().bg(swatch))
                    .child(div().text_color(theme.foreground).child(node.label.clone()))
                    .child(
                        div()
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.muted_foreground)
                            .child(format_metric(node_totals[idx])),
                    ),
            );
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(plot)
            .child(summary)
    }
}
