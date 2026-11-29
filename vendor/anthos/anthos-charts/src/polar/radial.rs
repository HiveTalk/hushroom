use std::cell::Cell;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use anthos_core::ActiveTheme;
use anthos_primitives::{child_id, slot_id};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ElementId, FontWeight, IntoElement,
    MouseMoveEvent, PathBuilder, Pixels, RenderOnce, SharedString, Window,
};

use crate::format_metric;

#[derive(Clone, Debug)]
pub struct RadialBar {
    pub label: SharedString,
    pub value: f32,
    pub max: f32,
    pub color_index: usize,
}

impl RadialBar {
    pub fn new(
        label: impl Into<SharedString>,
        value: f32,
        max: f32,
        color_index: usize,
    ) -> Self {
        Self {
            label: label.into(),
            value: value.max(0.0),
            max: max.max(1.0),
            color_index,
        }
    }
}

#[derive(IntoElement)]
pub struct RadialChart {
    id: ElementId,
    bars: Vec<RadialBar>,
    diameter: f32,
    sweep_fraction: f32,
    center_title: Option<SharedString>,
    center_subtitle: Option<SharedString>,
}

impl RadialChart {
    pub fn new(id: impl Into<ElementId>, bars: Vec<RadialBar>) -> Self {
        Self {
            id: id.into(),
            bars,
            diameter: 200.0,
            sweep_fraction: 1.0,
            center_title: None,
            center_subtitle: None,
        }
    }

    /// Render a 270° gauge arc (`0.75`) or 180° semicircle (`0.50`) instead of a full `1.0` ring.
    pub fn sweep_fraction(mut self, frac: f32) -> Self {
        self.sweep_fraction = frac.clamp(0.35, 1.0);
        self
    }

    pub fn diameter(mut self, px_size: f32) -> Self {
        self.diameter = px_size.max(120.0);
        self
    }

    pub fn center_label(
        mut self,
        title: impl Into<SharedString>,
        subtitle: impl Into<SharedString>,
    ) -> Self {
        self.center_title = Some(title.into());
        self.center_subtitle = Some(subtitle.into());
        self
    }
}

impl RenderOnce for RadialChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_state =
            window.use_keyed_state(slot_id(&self.id, "hovered_radial"), cx, |_, _| None::<usize>);
        let hovered = *hover_state.read(cx);

        let bars_paint = self.bars.clone();
        let n_bars = self.bars.len().max(1);
        let theme_paint = theme.clone();
        let sweep_total = TAU * self.sweep_fraction;
        let start_angle = -FRAC_PI_2 - (sweep_total - TAU) * 0.5 - PI_OFFSET(self.sweep_fraction);
        let radial_bounds = Rc::new(Cell::new(Bounds::default()));
        let radial_bounds_prep = radial_bounds.clone();

        let rings_canvas = canvas(
            move |bounds: Bounds<Pixels>, _w, _cx| {
                radial_bounds_prep.set(bounds);
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let cx_pt = f32::from(bounds.center().x);
                let cy_pt = f32::from(bounds.center().y);
                let max_r =
                    (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 12.0)
                        .max(24.0);
                let n = bars_paint.len().max(1);
                let stroke_w = if n == 1 {
                    14.0
                } else {
                    (36.0 / n as f32).clamp(8.0, 13.0)
                };
                let gap = stroke_w + 5.0;

                for (idx, bar) in bars_paint.iter().enumerate() {
                    let r = (max_r - gap * idx as f32).max(16.0);
                    let ratio = (bar.value / bar.max).clamp(0.02, 1.0);
                    let is_hov = hovered == Some(idx);

                    // Track arc
                    let track_steps = 48usize;
                    let mut track = PathBuilder::stroke(px(stroke_w));
                    for step in 0..=track_steps {
                        let a = start_angle + sweep_total * (step as f32 / track_steps as f32);
                        let p = point(px(cx_pt + r * a.cos()), px(cy_pt + r * a.sin()));
                        if step == 0 {
                            track.move_to(p);
                        } else {
                            track.line_to(p);
                        }
                    }
                    if let Ok(built) = track.build() {
                        window.paint_path(built, theme_paint.muted.opacity(0.65));
                    }

                    // Foreground progress arc
                    let fg_span = sweep_total * ratio;
                    let fg_steps = ((48.0 * ratio).ceil() as usize).clamp(4, 60);
                    let mut fg = PathBuilder::stroke(px(if is_hov {
                        stroke_w + 2.0
                    } else {
                        stroke_w
                    }));
                    for step in 0..=fg_steps {
                        let a = start_angle + fg_span * (step as f32 / fg_steps as f32);
                        let p = point(px(cx_pt + r * a.cos()), px(cy_pt + r * a.sin()));
                        if step == 0 {
                            fg.move_to(p);
                        } else {
                            fg.line_to(p);
                        }
                    }
                    let color = theme_paint.chart[bar.color_index % 5];
                    if let Ok(built) = fg.build() {
                        window.paint_path(
                            built,
                            if is_hov {
                                color
                            } else {
                                color.opacity(0.92)
                            },
                        );
                    }
                }
            },
        )
        .size(px(self.diameter));

        let active_bar = hovered.and_then(|i| self.bars.get(i));
        let title_str = active_bar
            .map(|b| SharedString::from(format_metric(b.value)))
            .or(self.center_title);
        let sub_str = active_bar
            .map(|b| b.label.clone())
            .or(self.center_subtitle);

        let center_overlay = title_str.map(|title| {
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
                        .child(title),
                )
                .children(sub_str.map(|sub| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(sub)
                }))
        });

        let legend = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2()
            .children(self.bars.iter().enumerate().map(|(idx, b)| {
                let is_hov = hovered == Some(idx);
                let hov_cell = hover_state.clone();
                let chip_id = child_id(&self.id, "radial_leg", idx);
                let color = theme.chart[b.color_index % 5];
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
                            .text_color(theme.muted_foreground)
                            .child(b.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.font_mono.clone())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(format_metric(b.value)),
                    )
            }));

        let radial_tooltip = active_bar.map(|b| {
            let swatch = theme.chart[b.color_index % 5];
            let pct = (b.value / b.max * 100.0).round() as u32;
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
                .child(div().text_color(theme.muted_foreground).child(b.label.clone()))
                .child(
                    div()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.popover_foreground)
                        .child(format!("{} ({pct}%)", format_metric(b.value))),
                )
        });

        let hov_move = hover_state.clone();
        let hov_leave = hover_state.clone();
        let stage_id = slot_id(&self.id, "radial_stage");

        div()
            .id(self.id)
            .flex()
            .flex_col()
            .items_center()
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
                        let b = radial_bounds.get();
                        let dx = f32::from(ev.position.x - b.center().x);
                        let dy = f32::from(ev.position.y - b.center().y);
                        let dist = dx.hypot(dy);
                        let max_r = (f32::from(b.size.width).min(f32::from(b.size.height)) * 0.5
                            - 12.0)
                            .max(24.0);
                        let stroke_w = if n_bars == 1 {
                            14.0
                        } else {
                            (36.0 / n_bars as f32).clamp(8.0, 13.0)
                        };
                        let gap = stroke_w + 5.0;
                        let mut hit = None;
                        for idx in 0..n_bars {
                            let ring_r = (max_r - gap * idx as f32).max(16.0);
                            if (dist - ring_r).abs() <= stroke_w * 0.7 + 3.0 {
                                hit = Some(idx);
                                break;
                            }
                        }
                        hov_move.update(app, |cur, app| {
                            if *cur != hit {
                                *cur = hit;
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
                            .child(rings_canvas)
                            .children(center_overlay),
                    )
                    .children(radial_tooltip),
            )
            .child(legend)
    }
}

#[allow(non_snake_case)]
fn PI_OFFSET(sweep_fraction: f32) -> f32 {
    if (sweep_fraction - 1.0).abs() < 0.01 {
        0.0
    } else {
        (1.0 - sweep_fraction) * std::f32::consts::PI
    }
}
