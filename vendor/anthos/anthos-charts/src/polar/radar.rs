use std::cell::Cell;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Corners, ElementId, FontWeight,
    IntoElement, MouseMoveEvent, PathBuilder, Pixels, Point, RenderOnce, SharedString, Window,
};

use crate::{
    nice_axis_ceil, render_floating_tooltip, render_static_legend, ChartSeries, TooltipIndicator,
};

#[derive(IntoElement)]
pub struct RadarChart {
    id: ElementId,
    categories: Vec<SharedString>,
    series: Vec<ChartSeries>,
    diameter: f32,
    show_dots: bool,
    show_legend: bool,
}

impl RadarChart {
    pub fn new(
        id: impl Into<ElementId>,
        categories: Vec<impl Into<SharedString>>,
        series: Vec<ChartSeries>,
    ) -> Self {
        Self {
            id: id.into(),
            categories: categories.into_iter().map(Into::into).collect(),
            series,
            diameter: 210.0,
            show_dots: true,
            show_legend: true,
        }
    }

    pub fn diameter(mut self, px_size: f32) -> Self {
        self.diameter = px_size.max(130.0);
        self
    }

    pub fn show_dots(mut self, show: bool) -> Self {
        self.show_dots = show;
        self
    }

    pub fn show_legend(mut self, show: bool) -> Self {
        self.show_legend = show;
        self
    }
}

impl RenderOnce for RadarChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_state =
            window.use_keyed_state(slot_id(&self.id, "hovered_axis"), cx, |_, _| None::<usize>);
        let hovered_idx = *hover_state.read(cx);

        let floating_tooltip = render_floating_tooltip(
            &self.categories,
            &self.series,
            hovered_idx,
            TooltipIndicator::Dot,
            cx,
        );
        let static_legend =
            render_static_legend(&self.series, self.show_legend, TooltipIndicator::Dot, cx);

        let n_axes = self.categories.len().max(3);
        let max_val = self
            .series
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .fold(1.0_f32, f32::max);
        let (ceil_val, _) = nice_axis_ceil(max_val);

        let series_paint = self.series.clone();
        let theme_paint = theme.clone();
        let show_dots = self.show_dots;
        let radar_bounds = Rc::new(Cell::new(Bounds::default()));
        let radar_bounds_prep = radar_bounds.clone();

        let web_canvas = canvas(
            move |bounds: Bounds<Pixels>, _w, _cx| {
                radar_bounds_prep.set(bounds);
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let cx_pt = f32::from(bounds.center().x);
                let cy_pt = f32::from(bounds.center().y);
                let radius =
                    (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 16.0)
                        .max(20.0);

                let angle_for =
                    |i: usize| -> f32 { -FRAC_PI_2 + TAU * (i as f32 / n_axes as f32) };

                // 4 concentric polygon grid rings
                for ring in 1..=4 {
                    let r = radius * (ring as f32 / 4.0);
                    let ring_pts: Vec<Point<Pixels>> = (0..n_axes)
                        .map(|i| {
                            let a = angle_for(i);
                            point(px(cx_pt + r * a.cos()), px(cy_pt + r * a.sin()))
                        })
                        .collect();
                    let mut grid = PathBuilder::stroke(px(1.0));
                    grid.add_polygon(&ring_pts, true);
                    if let Ok(built) = grid.build() {
                        window.paint_path(built, theme_paint.border.opacity(0.65));
                    }
                }

                // Radial spokes
                for i in 0..n_axes {
                    let a = angle_for(i);
                    let mut spoke = PathBuilder::stroke(px(1.0));
                    spoke.move_to(point(px(cx_pt), px(cy_pt)));
                    spoke.line_to(point(
                        px(cx_pt + radius * a.cos()),
                        px(cy_pt + radius * a.sin()),
                    ));
                    if let Ok(built) = spoke.build() {
                        window.paint_path(
                            built,
                            if hovered_idx == Some(i) {
                                theme_paint.foreground.opacity(0.6)
                            } else {
                                theme_paint.border.opacity(0.55)
                            },
                        );
                    }
                }

                // Series polygons
                for s in &series_paint {
                    let color = theme_paint.chart[s.color_index % 5];
                    let poly: Vec<Point<Pixels>> = (0..n_axes)
                        .map(|i| {
                            let val = s.values.get(i).copied().unwrap_or(0.0).max(0.0);
                            let r = radius * (val / ceil_val).clamp(0.04, 1.0);
                            let a = angle_for(i);
                            point(px(cx_pt + r * a.cos()), px(cy_pt + r * a.sin()))
                        })
                        .collect();

                    let mut fill_b = PathBuilder::fill();
                    fill_b.add_polygon(&poly, true);
                    if let Ok(built) = fill_b.build() {
                        window.paint_path(built, color.opacity(0.26));
                    }

                    let mut stroke_b = PathBuilder::stroke(px(2.0));
                    stroke_b.add_polygon(&poly, true);
                    if let Ok(built) = stroke_b.build() {
                        window.paint_path(built, color);
                    }

                    if show_dots {
                        for (i, &pt) in poly.iter().enumerate() {
                            let dot_r = if hovered_idx == Some(i) {
                                px(4.5)
                            } else {
                                px(3.0)
                            };
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(pt.x - dot_r, pt.y - dot_r),
                                        size(dot_r * 2.0, dot_r * 2.0),
                                    ),
                                    color,
                                )
                                .corner_radii(Corners::all(dot_r)),
                            );
                        }
                    }
                }
            },
        )
        .size(px(self.diameter));

        let axis_chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_1p5()
            .children(self.categories.into_iter().enumerate().map(|(idx, cat)| {
                let is_hov = hovered_idx == Some(idx);
                let hov_cell = hover_state.clone();
                let chip_id = child_id(&self.id, "radar_cat", idx);
                div()
                    .id(chip_id)
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius_xs())
                    .text_xs()
                    .when(is_hov, |d| {
                        d.bg(theme.accent)
                            .text_color(theme.accent_foreground)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!is_hov, |d| d.text_color(theme.muted_foreground))
                    .on_hover(move |entered, _w, app| {
                        hov_cell.update(app, |cur, app| {
                            let next = if *entered {
                                Some(idx)
                            } else if *cur == Some(idx) {
                                None
                            } else {
                                *cur
                            };
                            if *cur != next {
                                *cur = next;
                                app.notify();
                            }
                        });
                    })
                    .child(cat)
            }));

        let hov_move = hover_state.clone();
        let hov_leave = hover_state.clone();
        let stage_id = slot_id(&self.id, "radar_stage");

        div()
            .id(self.id)
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .min_w_0()
            .gap_2p5()
            .child(
                div()
                    .id(stage_id)
                    .relative()
                    .w_full()
                    .h(px(self.diameter))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_move(move |ev: &MouseMoveEvent, _w, app| {
                        let b = radar_bounds.get();
                        let dx = f32::from(ev.position.x - b.center().x);
                        let dy = f32::from(ev.position.y - b.center().y);
                        let dist = dx.hypot(dy);
                        let radius = (f32::from(b.size.width).min(f32::from(b.size.height)) * 0.5
                            - 16.0)
                            .max(20.0);
                        let next = if dist <= radius + 24.0 {
                            let rel = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(TAU);
                            let idx = ((rel / TAU * n_axes as f32).round() as usize) % n_axes;
                            Some(idx)
                        } else {
                            None
                        };
                        hov_move.update(app, |cur, app| {
                            if *cur != next {
                                *cur = next;
                                app.notify();
                            }
                        });
                    })
                    .on_hover(move |entered, _w, app| {
                        if !*entered {
                            hov_leave.update(app, |cur, app| {
                                if cur.is_some() {
                                    *cur = None;
                                    app.notify();
                                }
                            });
                        }
                    })
                    .child(web_canvas)
                    .children(floating_tooltip),
            )
            .child(axis_chips)
            .children(static_legend)
    }
}
