use std::cell::Cell;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, FontWeight, IntoElement, MouseMoveEvent,
    PathBuilder, Pixels, RenderOnce, SharedString, Window,
};

use super::PieChart;
use crate::format_metric;

impl RenderOnce for PieChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_state =
            window.use_keyed_state(slot_id(&self.id, "hovered_slice"), cx, |_, _| None::<usize>);
        let hovered = (*hover_state.read(cx)).or(self.active_index);

        let total: f32 = self.slices.iter().map(|s| s.value).sum::<f32>().max(0.001);
        let slices_paint = self.slices.clone();
        let slices_hit = self.slices.clone();
        let theme_paint = theme.clone();
        let inner_ratio = self.inner_radius_ratio;
        let pad = if self.slices.len() > 1 {
            self.pad_angle_rad
        } else {
            0.0
        };

        let wheel_bounds = Rc::new(Cell::new(Bounds::default()));
        let wheel_bounds_prep = wheel_bounds.clone();

        let wheel = canvas(
            move |bounds: Bounds<Pixels>, _w, _cx| {
                wheel_bounds_prep.set(bounds);
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let cx_pt = f32::from(bounds.center().x);
                let cy_pt = f32::from(bounds.center().y);
                let base_r =
                    (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 8.0)
                        .max(16.0);
                let inner_r = base_r * inner_ratio;

                let mut cursor = -FRAC_PI_2;
                let n_slices = slices_paint.len();
                for (idx, slice) in slices_paint.iter().enumerate() {
                    let span = (slice.value / total) * TAU;
                    if span <= 0.0005 {
                        continue;
                    }
                    // When `pad == 0.0` (standard seamless pie), overlap non-final wedges by
                    // `0.0045` rad so GPU polygon anti-aliasing never leaves a subpixel hairline gap.
                    let seam_overlap = if pad <= 0.0001 && n_slices > 1 && idx + 1 < n_slices {
                        0.0045
                    } else {
                        0.0
                    };
                    let a0 = cursor + pad * 0.5;
                    let a1 = (cursor + span - pad * 0.5 + seam_overlap).max(a0 + 0.002);
                    cursor += span;

                    let is_active = hovered == Some(idx);
                    let outer_r = if is_active { base_r + 5.0 } else { base_r };
                    let steps = (((a1 - a0) / TAU * 64.0).ceil() as usize).clamp(6, 64);

                    let mut path = PathBuilder::fill();
                    if inner_r <= 0.5 {
                        path.move_to(point(px(cx_pt), px(cy_pt)));
                        for step in 0..=steps {
                            let t = a0 + (a1 - a0) * (step as f32 / steps as f32);
                            path.line_to(point(
                                px(cx_pt + outer_r * t.cos()),
                                px(cy_pt + outer_r * t.sin()),
                            ));
                        }
                        path.close();
                    } else {
                        let start_outer =
                            point(px(cx_pt + outer_r * a0.cos()), px(cy_pt + outer_r * a0.sin()));
                        path.move_to(start_outer);
                        for step in 1..=steps {
                            let t = a0 + (a1 - a0) * (step as f32 / steps as f32);
                            path.line_to(point(
                                px(cx_pt + outer_r * t.cos()),
                                px(cy_pt + outer_r * t.sin()),
                            ));
                        }
                        for step in (0..=steps).rev() {
                            let t = a0 + (a1 - a0) * (step as f32 / steps as f32);
                            path.line_to(point(
                                px(cx_pt + inner_r * t.cos()),
                                px(cy_pt + inner_r * t.sin()),
                            ));
                        }
                        path.close();
                    }

                    let color = theme_paint.chart[slice.color_index % 5];
                    if let Ok(built) = path.build() {
                        window.paint_path(
                            built,
                            if is_active {
                                color
                            } else {
                                color.opacity(0.90)
                            },
                        );
                    }
                }
            },
        )
        .size(px(self.diameter));

        let active_slice = hovered.and_then(|i| self.slices.get(i));
        let display_title = active_slice
            .map(|s| SharedString::from(format_metric(s.value)))
            .or(self.center_title);
        let display_sub = active_slice
            .map(|s| s.label.clone())
            .or(self.center_subtitle);

        let center_overlay = (self.inner_radius_ratio >= 0.42 && display_title.is_some()).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.foreground)
                        .child(display_title.unwrap_or_default()),
                )
                .children(display_sub.map(|sub| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(sub)
                }))
        });

        let legend = self.show_legend.then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap_2()
                .children(self.slices.iter().enumerate().map(|(idx, s)| {
                    let is_hov = hovered == Some(idx);
                    let hov_cell = hover_state.clone();
                    let chip_id = child_id(&self.id, "slice_leg", idx);
                    let color = theme.chart[s.color_index % 5];
                    let pct = (s.value / total * 100.0).round() as u32;
                    div()
                        .id(chip_id)
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded(theme.radius_sm())
                        .when(is_hov, |d| d.bg(theme.accent))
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
                        .child(div().size(px(8.0)).rounded_xs().bg(color))
                        .child(
                            div()
                                .text_xs()
                                .text_color(if is_hov {
                                    theme.accent_foreground
                                } else {
                                    theme.muted_foreground
                                })
                                .child(s.label.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_family(theme.font_mono.clone())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(format!("{pct}%")),
                        )
                }))
        });

        let pie_tooltip = active_slice.map(|s| {
            let swatch = theme.chart[s.color_index % 5];
            let pct = (s.value / total * 100.0).round() as u32;
            div()
                .absolute()
                .top_1()
                .right_2()
                .px_2p5()
                .py_1p5()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover.opacity(0.96))
                .shadow_md()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .child(div().size(px(8.0)).rounded_xs().bg(swatch))
                .child(div().text_color(theme.muted_foreground).child(s.label.clone()))
                .child(
                    div()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.popover_foreground)
                        .child(format!("{} ({pct}%)", format_metric(s.value))),
                )
        });

        let hov_move = hover_state.clone();
        let hov_leave = hover_state.clone();
        let stage_id = slot_id(&self.id, "pie_stage");

        div()
            .id(self.id)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .min_w_0()
            .gap_3()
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
                        let b = wheel_bounds.get();
                        let dx = f32::from(ev.position.x - b.center().x);
                        let dy = f32::from(ev.position.y - b.center().y);
                        let dist = dx.hypot(dy);
                        let base_r = (f32::from(b.size.width).min(f32::from(b.size.height)) * 0.5
                            - 8.0)
                            .max(16.0);
                        let inner_r = base_r * inner_ratio;
                        let next = if dist >= inner_r * 0.80 && dist <= base_r + 8.0 {
                            let rel = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(TAU);
                            let mut acc = 0.0_f32;
                            let mut hit = None;
                            for (i, sl) in slices_hit.iter().enumerate() {
                                let span = (sl.value / total) * TAU;
                                if rel >= acc && rel < acc + span {
                                    hit = Some(i);
                                    break;
                                }
                                acc += span;
                            }
                            hit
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
                    .child(
                        div()
                            .relative()
                            .size(px(self.diameter))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(wheel)
                            .children(center_overlay),
                    )
                    .children(pie_tooltip),
            )
            .children(legend)
    }
}
