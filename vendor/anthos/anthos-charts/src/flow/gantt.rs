use anthos_core::ActiveTheme;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, FontWeight,
    IntoElement, Pixels, RenderOnce, SharedString, Window,
};

#[derive(Clone, Debug)]
pub struct GanttTask {
    pub id: SharedString,
    pub label: SharedString,
    pub start_unit: f32,
    pub duration_units: f32,
    pub progress_pct: u8,
    pub color_index: usize,
    pub depends_on: Option<usize>,
}

impl GanttTask {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        start_unit: f32,
        duration_units: f32,
        progress_pct: u8,
        color_index: usize,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            start_unit: start_unit.max(0.0),
            duration_units: duration_units.max(0.25),
            progress_pct: progress_pct.min(100),
            color_index,
            depends_on: None,
        }
    }

    pub fn depends_on(mut self, task_index: usize) -> Self {
        self.depends_on = Some(task_index);
        self
    }
}

#[derive(IntoElement)]
pub struct GanttChart {
    id: ElementId,
    tasks: Vec<GanttTask>,
    horizon_units: f32,
    unit_labels: Vec<SharedString>,
}

impl GanttChart {
    pub fn new(id: impl Into<ElementId>, tasks: Vec<GanttTask>, horizon_units: f32) -> Self {
        Self {
            id: id.into(),
            tasks,
            horizon_units: horizon_units.max(1.0),
            unit_labels: Vec::new(),
        }
    }

    pub fn unit_labels(
        mut self,
        labels: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.unit_labels = labels.into_iter().map(Into::into).collect();
        self
    }
}

impl RenderOnce for GanttChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let horizon = self.horizon_units;
        let row_h = 30.0_f32;
        let total_h = (self.tasks.len().max(1) as f32) * row_h;

        let mut labels_col = div().w(px(156.0)).flex_shrink_0().flex().flex_col();
        for t in &self.tasks {
            labels_col = labels_col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .h(px(row_h))
                    .flex()
                    .items_center()
                    .pr_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(t.label.clone()),
                    ),
            );
        }

        let tasks_paint = self.tasks.clone();
        let theme_paint = theme.clone();
        let n_ticks = self.unit_labels.len().max(4);

        let timeline_canvas = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                let w = f32::from(bounds.size.width).max(40.0);
                let h = f32::from(bounds.size.height).max(row_h);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                for tick in 0..=n_ticks {
                    let gx = ox + (tick as f32 / n_ticks as f32) * w;
                    window.paint_quad(fill(
                        Bounds::new(point(px(gx), px(oy)), size(px(1.0), px(h))),
                        theme_paint.border.opacity(0.55),
                    ));
                }

                for (idx, t) in tasks_paint.iter().enumerate() {
                    let x0 = ox + (t.start_unit / horizon).clamp(0.0, 1.0) * w;
                    let bw = ((t.duration_units / horizon) * w).clamp(6.0, (ox + w - x0).max(6.0));
                    let bar_h = 16.0_f32;
                    let y0 = oy + idx as f32 * row_h + (row_h - bar_h) * 0.5;
                    let color = theme_paint.chart[t.color_index % 5];
                    let r = 4.0_f32.min(bw * 0.5).min(bar_h * 0.5);

                    if let Some(dep_idx) = t.depends_on.filter(|&d| d < tasks_paint.len()) {
                        let dep = &tasks_paint[dep_idx];
                        let dep_end_x = ox
                            + ((dep.start_unit + dep.duration_units) / horizon).clamp(0.0, 1.0)
                                * w;
                        let dep_mid_y = oy + dep_idx as f32 * row_h + row_h * 0.5;
                        let cur_mid_y = y0 + bar_h * 0.5;
                        let conn_x = dep_end_x.min(x0);
                        let conn_w = (x0 - dep_end_x).abs().max(4.0);
                        window.paint_quad(fill(
                            Bounds::new(point(px(conn_x), px(dep_mid_y)), size(px(conn_w), px(1.0))),
                            theme_paint.muted_foreground.opacity(0.55),
                        ));
                        let vy = dep_mid_y.min(cur_mid_y);
                        let vh = (cur_mid_y - dep_mid_y).abs().max(1.0);
                        window.paint_quad(fill(
                            Bounds::new(point(px(x0), px(vy)), size(px(1.0), px(vh))),
                            theme_paint.muted_foreground.opacity(0.55),
                        ));
                    }

                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(x0), px(y0)), size(px(bw), px(bar_h))),
                            color.opacity(0.28),
                        )
                        .corner_radii(Corners::all(px(r))),
                    );
                    let fill_w = (bw * (t.progress_pct as f32 / 100.0)).max(if t.progress_pct > 0 {
                        3.0
                    } else {
                        0.0
                    });
                    if fill_w > 0.0 {
                        let fr = r.min(fill_w * 0.5);
                        window.paint_quad(
                            fill(Bounds::new(point(px(x0), px(y0)), size(px(fill_w), px(bar_h))), color)
                                .corner_radii(Corners::all(px(fr))),
                        );
                    }
                }
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(total_h));

        let mut header_ticks = div().w_full().min_w_0().flex().items_center().pl(px(156.0));
        for lbl in &self.unit_labels {
            header_ticks = header_ticks.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(lbl.clone()),
            );
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(!self.unit_labels.is_empty(), |d| d.child(header_ticks))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .child(labels_col)
                    .child(timeline_canvas),
            )
    }
}
