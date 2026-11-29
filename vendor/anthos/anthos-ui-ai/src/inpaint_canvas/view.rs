use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::ActiveTheme;
use anthos_primitives::slot_id;
use gpui::{
    canvas, div, fill, point, prelude::*, px, App, Bounds, Corners, ElementId, Entity, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, RenderOnce, SharedString,
    Size, Window,
};

use super::chrome::{render_inpaint_footer, render_inpaint_toolbar, ApplyInpaintCallback};
use super::model::{norm_from_bounds, InpaintMaskState, InpaintTool};

/// Interactive GPU brush-mask & region-inpainting canvas.
#[derive(IntoElement)]
pub struct InpaintCanvas {
    id: ElementId,
    state: Option<Entity<InpaintMaskState>>,
    canvas_height: Pixels,
    prompt_text: SharedString,
    run_label: SharedString,
    on_apply: Option<ApplyInpaintCallback>,
}

impl InpaintCanvas {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            state: None,
            canvas_height: px(256.0),
            prompt_text: SharedString::new_static(
                "Replace masked sky ridge with aurora borealis reflections",
            ),
            run_label: SharedString::new_static("Run Inpaint"),
            on_apply: None,
        }
    }

    pub fn state(mut self, state: &Entity<InpaintMaskState>) -> Self {
        self.state = Some(state.clone());
        self
    }

    pub fn canvas_height(mut self, height: Pixels) -> Self {
        self.canvas_height = height;
        self
    }

    pub fn prompt_text(mut self, prompt: impl Into<SharedString>) -> Self {
        self.prompt_text = prompt.into();
        self
    }

    pub fn run_label(mut self, label: impl Into<SharedString>) -> Self {
        self.run_label = label.into();
        self
    }

    pub fn on_apply(mut self, handler: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_apply = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for InpaintCanvas {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fallback = window.use_keyed_state(slot_id(&self.id, "mask_state"), cx, |_, _| {
            InpaintMaskState::seeded_demo()
        });
        let st_ent = self.state.unwrap_or(fallback);
        let snap = st_ent.read(cx).clone();
        let coverage = snap.coverage_percent();
        let outer_r = theme.radius_xl();

        let bounds_cell: Rc<Cell<Bounds<Pixels>>> = Rc::new(Cell::new(Bounds::default()));
        let (b_paint, b_down, b_move) = (
            bounds_cell.clone(),
            bounds_cell.clone(),
            bounds_cell.clone(),
        );
        let (st_down, st_move) = (st_ent.clone(), st_ent.clone());

        let toolbar = render_inpaint_toolbar(&self.id, &snap, coverage, &st_ent, &theme);

        let strokes_paint = snap.strokes;
        let show_mask = snap.show_mask;
        let hover_pt = snap.hover_norm;
        let brush_rad = snap.brush_radius_norm;
        let is_eraser = snap.tool == InpaintTool::Eraser;
        let bg_col = theme.surface_sunken();
        let scene_a = theme.chart[1];
        let scene_b = theme.chart[2];
        let mask_col = theme.primary;
        let erase_col = theme.background;
        let ring_col = if is_eraser {
            theme.destructive
        } else {
            theme.ring
        };

        let paint_surface = div()
            .id(slot_id(&self.id, "paint_stage"))
            .w_full()
            .h(self.canvas_height)
            .overflow_hidden()
            .cursor_crosshair()
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if let Some((nx, ny)) = norm_from_bounds(ev.position, b_down.get()) {
                    st_down.update(cx, |s, cx| {
                        s.hover_norm = Some((nx, ny));
                        s.begin_stroke(nx, ny);
                        cx.notify();
                    });
                }
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                if let Some((nx, ny)) = norm_from_bounds(ev.position, b_move.get()) {
                    let dragging = ev.pressed_button == Some(MouseButton::Left);
                    st_move.update(cx, |s, cx| {
                        s.hover_norm = Some((nx, ny));
                        if dragging {
                            s.extend_stroke(nx, ny);
                        }
                        cx.notify();
                    });
                }
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds: Bounds<Pixels>, _, window, _cx| {
                        b_paint.set(bounds);
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        if w <= 2.0 || h <= 2.0 {
                            return;
                        }
                        let ox = f32::from(bounds.origin.x);
                        let oy = f32::from(bounds.origin.y);

                        // Procedural architectural horizon scene
                        window.paint_quad(fill(bounds, bg_col));
                        let upper = Bounds::new(
                            bounds.origin,
                            Size {
                                width: bounds.size.width,
                                height: px(h * 0.62),
                            },
                        );
                        window.paint_quad(fill(upper, scene_b.opacity(0.14)));

                        let sun_d = (w.min(h) * 0.24).max(12.0);
                        let sun_b = Bounds::new(
                            point(
                                px(ox + w * 0.66 - sun_d * 0.5),
                                px(oy + h * 0.28 - sun_d * 0.5),
                            ),
                            Size {
                                width: px(sun_d),
                                height: px(sun_d),
                            },
                        );
                        window.paint_quad(
                            fill(sun_b, scene_a.opacity(0.45))
                                .corner_radii(Corners::all(px(sun_d * 0.5))),
                        );

                        let mut mountain = PathBuilder::fill();
                        mountain.move_to(point(px(ox), px(oy + h)));
                        mountain.line_to(point(px(ox), px(oy + h * 0.64)));
                        mountain.line_to(point(px(ox + w * 0.28), px(oy + h * 0.38)));
                        mountain.line_to(point(px(ox + w * 0.56), px(oy + h * 0.56)));
                        mountain.line_to(point(px(ox + w * 0.82), px(oy + h * 0.34)));
                        mountain.line_to(point(px(ox + w), px(oy + h * 0.54)));
                        mountain.line_to(point(px(ox + w), px(oy + h)));
                        mountain.close();
                        if let Ok(p) = mountain.build() {
                            window.paint_path(p, scene_b.opacity(0.32));
                        }

                        // Paint recorded mask & eraser strokes
                        if show_mask {
                            let ref_dim = w.min(h);
                            for stroke in &strokes_paint {
                                if stroke.points_norm.is_empty() {
                                    continue;
                                }
                                let diam = (stroke.radius_norm * 2.0 * ref_dim).max(6.0);
                                let half_r = px(diam * 0.5);
                                let col = if stroke.erase {
                                    erase_col.opacity(0.75)
                                } else {
                                    mask_col.opacity(0.42)
                                };

                                if stroke.points_norm.len() >= 2 {
                                    let mut pb = PathBuilder::stroke(px(diam));
                                    let (sx, sy) = stroke.points_norm[0];
                                    pb.move_to(point(px(ox + sx * w), px(oy + sy * h)));
                                    for &(nx, ny) in &stroke.points_norm[1..] {
                                        pb.line_to(point(px(ox + nx * w), px(oy + ny * h)));
                                    }
                                    if let Ok(path) = pb.build() {
                                        window.paint_path(path, col);
                                    }
                                }

                                // Rounded dab caps on first & last vertex (clamped to exact half-size)
                                let endpoints = [
                                    stroke.points_norm.first().copied(),
                                    stroke.points_norm.last().copied(),
                                ];
                                for &(nx, ny) in endpoints.iter().flatten() {
                                    let dab = Bounds::new(
                                        point(
                                            px(ox + nx * w - diam * 0.5),
                                            px(oy + ny * h - diam * 0.5),
                                        ),
                                        Size {
                                            width: px(diam),
                                            height: px(diam),
                                        },
                                    );
                                    window.paint_quad(
                                        fill(dab, col).corner_radii(Corners::all(half_r)),
                                    );
                                }
                            }
                        }

                        // Live brush cursor reticle
                        if let Some((hx, hy)) = hover_pt {
                            let diam = (brush_rad * 2.0 * w.min(h)).max(8.0);
                            let half_r = px(diam * 0.5);
                            let reticle = Bounds::new(
                                point(
                                    px(ox + hx * w - diam * 0.5),
                                    px(oy + hy * h - diam * 0.5),
                                ),
                                Size {
                                    width: px(diam),
                                    height: px(diam),
                                },
                            );
                            window.paint_quad(
                                gpui::quad(
                                    reticle,
                                    Corners::all(half_r),
                                    ring_col.opacity(0.10),
                                    gpui::Edges::all(px(1.5)),
                                    ring_col.opacity(0.85),
                                    gpui::BorderStyle::Solid,
                                ),
                            );
                        }
                    },
                )
                .size_full(),
            );

        let footer = render_inpaint_footer(
            &self.id,
            self.prompt_text,
            self.run_label,
            coverage,
            self.on_apply,
            &theme,
        );

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(outer_r)
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .shadow_sm()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(paint_surface)
            .child(footer)
    }
}
