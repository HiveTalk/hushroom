//! Hierarchical & Multi-Stage Flow Charts: [`Treemap`] and [`SankeyChart`].

mod sankey;

pub use sankey::{SankeyChart, SankeyLink, SankeyNode};

use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, FontWeight,
    IntoElement, Pixels, RenderOnce, SharedString, Window,
};

use crate::format_metric;

// ---------------------------------------------------------------------------
// Treemap
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct TreemapNode {
    pub label: SharedString,
    pub value: f32,
    pub category_slot: usize,
}

impl TreemapNode {
    pub fn new(label: impl Into<SharedString>, value: f32, category_slot: usize) -> Self {
        Self {
            label: label.into(),
            value: value.max(0.0),
            category_slot,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreemapRect {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub share: f32,
}

/// Binary slice-and-dice proportional 2D treemap layout over `(0, 0, width, height)`.
pub fn layout_treemap_rects(nodes: &[TreemapNode], width: f32, height: f32) -> Vec<TreemapRect> {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let mut indexed: Vec<(usize, f32)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.value > 0.0)
        .map(|(i, n)| (i, n.value))
        .collect();
    if indexed.is_empty() {
        return Vec::new();
    }
    indexed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let total: f32 = indexed.iter().map(|(_, v)| *v).sum::<f32>().max(1e-5);

    let mut out = Vec::with_capacity(indexed.len());
    subdivide_treemap(&indexed, 0.0, 0.0, w, h, total, &mut out);
    out.sort_by_key(|r| r.index);
    out
}

fn subdivide_treemap(
    items: &[(usize, f32)],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    root_total: f32,
    out: &mut Vec<TreemapRect>,
) {
    if items.is_empty() {
        return;
    }
    if items.len() == 1 {
        let (index, val) = items[0];
        out.push(TreemapRect {
            index,
            x,
            y,
            width: w.max(0.0),
            height: h.max(0.0),
            share: (val / root_total).clamp(0.0, 1.0),
        });
        return;
    }

    let sum: f32 = items.iter().map(|(_, v)| *v).sum::<f32>().max(1e-5);
    let half = sum * 0.5;
    let mut acc = 0.0_f32;
    let mut split = 1usize;
    for (idx, &(_, v)) in items.iter().enumerate() {
        acc += v;
        if acc >= half || idx + 1 == items.len() {
            split = (idx + 1).clamp(1, items.len() - 1);
            break;
        }
    }
    let left_sum: f32 = items[..split].iter().map(|(_, v)| *v).sum();
    let ratio = (left_sum / sum).clamp(0.05, 0.95);

    if w >= h {
        let left_w = w * ratio;
        subdivide_treemap(&items[..split], x, y, left_w, h, root_total, out);
        subdivide_treemap(&items[split..], x + left_w, y, w - left_w, h, root_total, out);
    } else {
        let top_h = h * ratio;
        subdivide_treemap(&items[..split], x, y, w, top_h, root_total, out);
        subdivide_treemap(&items[split..], x, y + top_h, w, h - top_h, root_total, out);
    }
}

#[derive(IntoElement)]
pub struct Treemap {
    id: ElementId,
    nodes: Vec<TreemapNode>,
    height: f32,
}

impl Treemap {
    pub fn new(id: impl Into<ElementId>, nodes: Vec<TreemapNode>) -> Self {
        Self {
            id: id.into(),
            nodes,
            height: 240.0,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.clamp(120.0, 640.0);
        self
    }
}

impl RenderOnce for Treemap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_ent =
            window.use_keyed_state(slot_id(&self.id, "active"), cx, |_, _| None::<usize>);
        let active_idx = *active_ent.read(cx);

        let nodes_paint = self.nodes.clone();
        let theme_paint = theme.clone();
        let h_px = self.height;

        let plot = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                let w = f32::from(bounds.size.width).max(1.0);
                let h = f32::from(bounds.size.height).max(1.0);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                let rects = layout_treemap_rects(&nodes_paint, w, h);
                let gap = 2.0_f32;
                let base_r = f32::from(theme_paint.radius_sm());

                for r in &rects {
                    let node = &nodes_paint[r.index];
                    let color = theme_paint.chart[node.category_slot % 5];
                    let rw = (r.width - gap * 2.0).max(1.0);
                    let rh = (r.height - gap * 2.0).max(1.0);
                    let rx = ox + r.x + gap;
                    let ry = oy + r.y + gap;
                    let corner = base_r.min(rw * 0.5).min(rh * 0.5);
                    let is_sel = active_idx == Some(r.index);
                    let quad_bounds = Bounds::new(point(px(rx), px(ry)), size(px(rw), px(rh)));
                    window.paint_quad(
                        fill(quad_bounds, if is_sel { color } else { color.opacity(0.84) })
                            .corner_radii(Corners::all(px(corner))),
                    );
                }
            },
        )
        .w_full()
        .h(px(h_px));

        let mut legend = div().w_full().min_w_0().flex().flex_wrap().items_center().gap_2();
        let total: f32 = self.nodes.iter().map(|n| n.value).sum::<f32>().max(1e-5);
        for (idx, n) in self.nodes.iter().enumerate() {
            let swatch = theme.chart[n.category_slot % 5];
            let pct = (n.value / total * 100.0).round() as u32;
            let ent = active_ent.clone();
            let is_sel = active_idx == Some(idx);
            legend = legend.child(
                div()
                    .id(child_id(&self.id, "tile", idx))
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius_sm())
                    .border_1()
                    .border_color(if is_sel { swatch } else { theme.border })
                    .bg(if is_sel {
                        swatch.opacity(0.14)
                    } else {
                        theme.muted.opacity(0.35)
                    })
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .on_click(move |_, _, cx| {
                        ent.update(cx, |s, cx| {
                            *s = if *s == Some(idx) { None } else { Some(idx) };
                            cx.notify();
                        });
                    })
                    .child(div().size(px(8.0)).rounded_xs().bg(swatch))
                    .child(
                        div()
                            .text_color(theme.foreground)
                            .font_weight(FontWeight::MEDIUM)
                            .child(n.label.clone()),
                    )
                    .child(
                        div()
                            .font_family(theme.font_mono.clone())
                            .text_color(theme.muted_foreground)
                            .child(format!("{} ({pct}%)", format_metric(n.value))),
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
            .child(legend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn treemap_conserves_total_area_and_shares() {
        let nodes = vec![
            TreemapNode::new("Compute", 50.0, 0),
            TreemapNode::new("Storage", 30.0, 1),
            TreemapNode::new("Network", 20.0, 2),
        ];
        let rects = layout_treemap_rects(&nodes, 400.0, 200.0);
        assert_eq!(rects.len(), 3);
        let area_sum: f32 = rects.iter().map(|r| r.width * r.height).sum();
        assert!((area_sum - 80_000.0).abs() < 1.0);
        let share_sum: f32 = rects.iter().map(|r| r.share).sum();
        assert!((share_sum - 1.0).abs() < 1e-4);
    }
}
