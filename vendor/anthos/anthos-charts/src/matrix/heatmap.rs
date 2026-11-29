use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, Window};

use crate::format_metric;

#[derive(IntoElement)]
pub struct Heatmap {
    id: ElementId,
    row_labels: Vec<SharedString>,
    col_labels: Vec<SharedString>,
    values: Vec<Vec<f32>>,
    color_index: usize,
    cell_height: f32,
}

impl Heatmap {
    pub fn new(
        id: impl Into<ElementId>,
        row_labels: impl IntoIterator<Item = impl Into<SharedString>>,
        col_labels: impl IntoIterator<Item = impl Into<SharedString>>,
        values: Vec<Vec<f32>>,
    ) -> Self {
        Self {
            id: id.into(),
            row_labels: row_labels.into_iter().map(Into::into).collect(),
            col_labels: col_labels.into_iter().map(Into::into).collect(),
            values,
            color_index: 0,
            cell_height: 28.0,
        }
    }

    pub fn color_index(mut self, idx: usize) -> Self {
        self.color_index = idx;
        self
    }

    pub fn cell_height(mut self, height: f32) -> Self {
        self.cell_height = height.clamp(16.0, 56.0);
        self
    }
}

impl RenderOnce for Heatmap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_ent = window.use_keyed_state(slot_id(&self.id, "hover_cell"), cx, |_, _| {
            None::<(usize, usize)>
        });
        let hovered = *hover_ent.read(cx);

        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for row in &self.values {
            for &v in row {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
        if !min_v.is_finite() {
            min_v = 0.0;
            max_v = 1.0;
        }
        let span = (max_v - min_v).max(1e-4);
        let base_color = theme.chart[self.color_index % 5];

        let mut header_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .child(div().w(px(64.0)).flex_shrink_0());
        for col_lbl in &self.col_labels {
            header_row = header_row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(theme.muted_foreground)
                    .child(col_lbl.clone()),
            );
        }

        let mut grid = div().w_full().min_w_0().flex().flex_col().gap_1().child(header_row);
        let n_cols = self.col_labels.len().max(1);

        for (r_idx, r_lbl) in self.row_labels.iter().enumerate() {
            let mut row_el = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(theme.muted_foreground)
                        .child(r_lbl.clone()),
                );

            for c_idx in 0..n_cols {
                let val = self
                    .values
                    .get(r_idx)
                    .and_then(|r| r.get(c_idx))
                    .copied()
                    .unwrap_or(0.0);
                let norm = ((val - min_v) / span).clamp(0.0, 1.0);
                let alpha = 0.12 + norm * 0.82;
                let is_hov = hovered == Some((r_idx, c_idx));
                let h_ent = hover_ent.clone();

                row_el = row_el.child(
                    div()
                        .id(child_id(&self.id, "hm_cell", r_idx * n_cols + c_idx))
                        .flex_1()
                        .min_w_0()
                        .h(px(self.cell_height))
                        .rounded(theme.radius_xs())
                        .border_1()
                        .border_color(if is_hov {
                            theme.foreground
                        } else {
                            theme.border.opacity(0.35)
                        })
                        .bg(base_color.opacity(alpha))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(theme.font_mono.clone())
                        .text_size(px(10.5))
                        .text_color(if norm > 0.55 {
                            theme.primary_foreground
                        } else {
                            theme.foreground
                        })
                        .on_hover(move |inside, _, app| {
                            h_ent.update(app, |slot, cx| {
                                *slot = if *inside { Some((r_idx, c_idx)) } else { None };
                                cx.notify();
                            });
                        })
                        .child(format_metric(val)),
                );
            }
            grid = grid.child(row_el);
        }

        let readout = hovered.and_then(|(r, c)| {
            let rl = self.row_labels.get(r)?.clone();
            let cl = self.col_labels.get(c)?.clone();
            let v = self.values.get(r)?.get(c).copied().unwrap_or(0.0);
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .pt_1()
                    .font_family(theme.font_mono.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{rl} × {cl}: {}", format_metric(v))),
            )
        });

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(grid)
            .when_some(readout, |d, r| d.child(r))
    }
}
