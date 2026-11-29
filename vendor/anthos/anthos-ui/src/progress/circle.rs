//! Circular progress ring indicator with optional determinate tween and centered slot.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme, ControlSize, Instant, Sizable};
use anthos_primitives::slot_id;
use gpui::{
    canvas, div, point, prelude::*, px, AnyElement, App, Bounds, ElementId, Hsla, IntoElement,
    PathBuilder, Pixels, RenderOnce, StyleRefinement, Styled, Window,
};

const CIRCLE_SEGMENTS: usize = 48;

struct CircleAnimState {
    from_val: f32,
    to_val: f32,
    started_at: Instant,
    spin_origin: Instant,
}

impl CircleAnimState {
    const DURATION: Duration = Duration::from_millis(320);

    fn sample(&self, now: Instant) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= Self::DURATION || (self.to_val - self.from_val).abs() < 0.05 {
            (self.to_val, false)
        } else {
            let t = motion::ease_out_cubic(elapsed.as_secs_f32() / Self::DURATION.as_secs_f32());
            (self.from_val + (self.to_val - self.from_val) * t, true)
        }
    }
}

fn paint_circle_arc(
    window: &mut Window,
    cx_pt: f32,
    cy_pt: f32,
    radius: f32,
    start_rad: f32,
    sweep_rad: f32,
    thickness: Pixels,
    color: Hsla,
) {
    if sweep_rad.abs() <= 1e-4 {
        return;
    }
    let ratio = (sweep_rad.abs() / TAU).clamp(0.0, 1.0);
    let steps = ((CIRCLE_SEGMENTS as f32 * ratio).ceil() as usize).clamp(4, CIRCLE_SEGMENTS);
    let mut builder = PathBuilder::stroke(thickness);
    for i in 0..=steps {
        let ang = start_rad + sweep_rad * (i as f32 / steps as f32);
        let pt = point(px(cx_pt + radius * ang.cos()), px(cy_pt + radius * ang.sin()));
        if i == 0 {
            builder.move_to(pt);
        } else {
            builder.line_to(pt);
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

#[derive(IntoElement)]
pub struct ProgressCircle {
    id: ElementId,
    value: f32,
    size: ControlSize,
    stroke_width: Option<Pixels>,
    color: Option<Hsla>,
    loading: bool,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl ProgressCircle {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            value: 0.0,
            size: ControlSize::default(),
            stroke_width: None,
            color: None,
            loading: false,
            children: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn value(mut self, value: f32) -> Self {
        self.value = if value.is_finite() {
            value.clamp(0.0, 100.0)
        } else {
            0.0
        };
        self
    }

    pub fn stroke_width(mut self, width: impl Into<Pixels>) -> Self {
        self.stroke_width = Some(width.into());
        self
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
}

impl Sizable for ProgressCircle {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl ParentElement for ProgressCircle {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for ProgressCircle {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ProgressCircle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let reduced = motion::reduced_motion();
        let (default_diameter, default_stroke) = match self.size {
            ControlSize::Xs => (px(24.0), px(2.5)),
            ControlSize::Sm => (px(32.0), px(3.0)),
            ControlSize::Md => (px(48.0), px(4.0)),
            ControlSize::Lg => (px(72.0), px(5.5)),
        };
        let stroke = self.stroke_width.unwrap_or(default_stroke);
        let fill_color = self.color.unwrap_or(theme.primary);
        let track_color = fill_color.opacity(0.18);

        let now = Instant::now();
        let target = self.value;
        let state = window.use_keyed_state(slot_id(&self.id, "circle_anim"), cx, |_, _| {
            CircleAnimState {
                from_val: target,
                to_val: target,
                started_at: now.checked_sub(CircleAnimState::DURATION).unwrap_or(now),
                spin_origin: now,
            }
        });

        let (current_val, spin_phase, needs_frame) = state.update(cx, |s, _| {
            if reduced {
                s.from_val = target;
                s.to_val = target;
                return (target, 0.0f32, false);
            }
            let (cur, _) = s.sample(now);
            if (s.to_val - target).abs() > 0.05 {
                s.from_val = cur;
                s.to_val = target;
                s.started_at = now;
            }
            let (val, tweening) = s.sample(now);
            let phase = (now.saturating_duration_since(s.spin_origin).as_secs_f32() / 0.9) % 1.0;
            (val, phase, tweening || self.loading)
        });

        if needs_frame {
            window.request_animation_frame();
        }

        let is_loading = self.loading;
        let (start_rad, sweep_rad) = if is_loading {
            (-FRAC_PI_2 + spin_phase * TAU, TAU * 0.28)
        } else {
            (-FRAC_PI_2, TAU * (current_val / 100.0).clamp(0.0, 1.0))
        };

        let ring_canvas = canvas(
            move |bounds: Bounds<Pixels>, _window, _cx| bounds,
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let cx_pt = f32::from(bounds.center().x);
                let cy_pt = f32::from(bounds.center().y);
                let min_dim = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                let radius = (min_dim * 0.5 - f32::from(stroke) * 0.5 - 1.0).max(4.0);
                paint_circle_arc(window, cx_pt, cy_pt, radius, -FRAC_PI_2, TAU, stroke, track_color);
                if sweep_rad > 1e-3 {
                    paint_circle_arc(window, cx_pt, cy_pt, radius, start_rad, sweep_rad, stroke, fill_color);
                }
            },
        )
        .size_full();

        let root = div()
            .id(self.id)
            .relative()
            .flex_shrink_0()
            .size(default_diameter)
            .child(div().absolute().inset_0().child(ring_canvas))
            .when(!self.children.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(self.children),
                )
            });

        refine_style(root, &self.style)
    }
}
