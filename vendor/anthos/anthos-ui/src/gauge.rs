//! GPU-accelerated 270-degree radial [`Gauge`] meter (`shadcn/ui` v4).

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme, ControlSize, Instant, Sizable};
use anthos_primitives::slot_id;
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ElementId, FontWeight, Hsla, IntoElement,
    PathBuilder, Pixels, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

struct GaugeAnimState {
    from_val: f32,
    to_val: f32,
    started_at: Instant,
}

impl GaugeAnimState {
    const DURATION: Duration = Duration::from_millis(380);

    fn sample(&self, now: Instant, eps: f32) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= Self::DURATION || (self.to_val - self.from_val).abs() <= eps {
            (self.to_val, false)
        } else {
            let t = motion::ease_out_cubic(elapsed.as_secs_f32() / Self::DURATION.as_secs_f32());
            (self.from_val + (self.to_val - self.from_val) * t, true)
        }
    }
}

const GAUGE_SEGMENTS: usize = 36;
const GAUGE_START_RAD: f32 = 3.0 * FRAC_PI_4;
const GAUGE_SWEEP_RAD: f32 = 3.0 * FRAC_PI_2;

/// Semantic color mode for [`Gauge`] active arc.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GaugeTone {
    #[default]
    Primary,
    Success,
    Warning,
    Destructive,
    /// Transitions automatically across `Success` (< 65%), `Warning` (65%..85%), and `Destructive` (>= 85%).
    AutoThreshold,
}

/// Normalize `value` into `[0.0, 1.0]` over `[min, max]`, handling degenerate or non-finite inputs safely.
#[inline]
pub fn gauge_ratio(value: f32, min: f32, max: f32) -> f32 {
    let span = max - min;
    if !value.is_finite() || !span.is_finite() || span <= 1e-6 {
        0.0
    } else {
        ((value - min) / span).clamp(0.0, 1.0)
    }
}

/// Compute `(start_angle_rad, end_angle_rad)` for a 270-degree symmetric radial sweep (`ratio` in `0.0..=1.0`).
#[inline]
pub fn gauge_arc_angles(ratio: f32) -> (f32, f32) {
    let r = if ratio.is_finite() { ratio.clamp(0.0, 1.0) } else { 0.0 };
    (GAUGE_START_RAD, GAUGE_START_RAD + GAUGE_SWEEP_RAD * r)
}

fn format_gauge_readout(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if (value - value.round()).abs() < 0.05 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

fn paint_arc_polyline(
    window: &mut Window, cx_pt: f32, cy_pt: f32, radius: f32,
    start_rad: f32, end_rad: f32, steps: usize, thickness: Pixels, color: Hsla,
) {
    if steps == 0 || (end_rad - start_rad).abs() <= 1e-4 {
        return;
    }
    let mut builder = PathBuilder::stroke(thickness);
    for i in 0..=steps {
        let ang = start_rad + (end_rad - start_rad) * (i as f32 / steps as f32);
        let pt = point(px(cx_pt + radius * ang.cos()), px(cy_pt + radius * ang.sin()));
        if i == 0 { builder.move_to(pt); } else { builder.line_to(pt); }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// GPU-accelerated 270-degree arc radial meter with semantic threshold coloring.
#[derive(IntoElement)]
pub struct Gauge {
    id: ElementId,
    value: f32,
    min: f32,
    max: f32,
    size_preset: ControlSize,
    size: Option<Pixels>,
    thickness: Option<Pixels>,
    label: Option<SharedString>,
    unit_suffix: SharedString,
    tone: GaugeTone,
    style: StyleRefinement,
}

impl Gauge {
    #[track_caller]
    pub fn new(value: f32) -> Self {
        let loc = core::panic::Location::caller();
        let auto_id = SharedString::from(format!("gauge:{}:{}:{}", loc.file(), loc.line(), loc.column()));
        Self {
            id: ElementId::Name(auto_id),
            value,
            min: 0.0,
            max: 100.0,
            size_preset: ControlSize::default(),
            size: None,
            thickness: None,
            label: None,
            unit_suffix: SharedString::new_static("%"),
            tone: GaugeTone::Primary,
            style: StyleRefinement::default(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self { self.id = id.into(); self }
    pub fn min(mut self, min: f32) -> Self { self.min = min; self }
    pub fn max(mut self, max: f32) -> Self { self.max = max; self }
    pub fn range(mut self, min: f32, max: f32) -> Self { self.min = min; self.max = max; self }
    pub fn size(mut self, size: impl Into<Pixels>) -> Self { self.size = Some(size.into()); self }
    pub fn thickness(mut self, thickness: impl Into<Pixels>) -> Self { self.thickness = Some(thickness.into()); self }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self { self.label = Some(label.into()); self }
    pub fn unit_suffix(mut self, suffix: impl Into<SharedString>) -> Self { self.unit_suffix = suffix.into(); self }
    pub fn tone(mut self, tone: GaugeTone) -> Self { self.tone = tone; self }
}

impl Sizable for Gauge {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size_preset = size;
        self
    }
}

impl Styled for Gauge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Gauge {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (preset_size, preset_thickness) = match self.size_preset {
            ControlSize::Xs => (px(72.0), px(6.0)),
            ControlSize::Sm => (px(96.0), px(8.0)),
            ControlSize::Md => (px(120.0), px(10.0)),
            ControlSize::Lg => (px(156.0), px(12.0)),
        };
        let resolved_size = self.size.unwrap_or(preset_size);
        let thickness = self.thickness.unwrap_or(preset_thickness);
        let target = if self.value.is_finite() { self.value } else { self.min };
        let eps = ((self.max - self.min).abs() * 0.0005).max(0.01);

        let animated_val = if motion::reduced_motion() {
            target
        } else {
            let now = Instant::now();
            let anim_state = window.use_keyed_state(slot_id(&self.id, "tween"), cx, |_, _| {
                GaugeAnimState {
                    from_val: target,
                    to_val: target,
                    started_at: now - GaugeAnimState::DURATION,
                }
            });

            let (val, animating) = anim_state.update(cx, |s, _| {
                let (cur, _) = s.sample(now, eps);
                if (s.to_val - target).abs() > eps {
                    s.from_val = cur;
                    s.to_val = target;
                    s.started_at = now;
                }
                s.sample(now, eps)
            });

            if animating {
                window.request_animation_frame();
            }
            val
        };

        let ratio = gauge_ratio(animated_val, self.min, self.max);
        let active_color = match self.tone {
            GaugeTone::Primary => theme.primary,
            GaugeTone::Success => theme.chart[1],
            GaugeTone::Warning => theme.chart[3],
            GaugeTone::Destructive => theme.destructive,
            GaugeTone::AutoThreshold => {
                if ratio >= 0.85 {
                    theme.destructive
                } else if ratio >= 0.65 {
                    theme.chart[3]
                } else {
                    theme.chart[1]
                }
            }
        };
        let track_color = theme.muted;
        let (a0, a1) = gauge_arc_angles(ratio);

        let arc_canvas = canvas(
            move |bounds: Bounds<Pixels>, _window, _cx| bounds,
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let cx_pt = f32::from(bounds.center().x);
                let cy_pt = f32::from(bounds.center().y);
                let min_dim = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                let radius = (min_dim * 0.5 - f32::from(thickness) * 0.5 - 2.0).max(8.0);
                paint_arc_polyline(window, cx_pt, cy_pt, radius, GAUGE_START_RAD, GAUGE_START_RAD + GAUGE_SWEEP_RAD, GAUGE_SEGMENTS, thickness, track_color);
                if ratio > 0.001 {
                    let steps = ((GAUGE_SEGMENTS as f32 * ratio).ceil() as usize).clamp(1, GAUGE_SEGMENTS);
                    paint_arc_polyline(window, cx_pt, cy_pt, radius, a0, a1, steps, thickness, active_color);
                }
            },
        )
        .size_full();

        let clamped_val = if self.max >= self.min { animated_val.clamp(self.min, self.max) } else { animated_val };
        let readout = SharedString::from(format_gauge_readout(clamped_val));
        let compact = f32::from(resolved_size) < 104.0;

        let ring = div()
            .relative()
            .size(resolved_size)
            .flex_shrink_0()
            .child(div().absolute().inset_0().child(arc_canvas))
            .child(
                div().absolute().inset_0().size_full().flex().flex_col().items_center().justify_center().px_2().child(
                    div().flex().items_baseline().justify_center().gap_0p5()
                        .child(div().when(compact, |d| d.text_base()).when(!compact, |d| d.text_xl()).font_weight(FontWeight::BOLD).text_color(theme.foreground).child(readout))
                        .when(!self.unit_suffix.is_empty(), |d| d.child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child(self.unit_suffix))),
                ),
            );

        let root = div().id(self.id).flex().flex_col().items_center().gap_1p5().child(ring).when_some(self.label, |d, lbl| {
            d.child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child(lbl))
        });

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn ratio_and_arc_angles_are_exact_and_clamped() {
        assert!((gauge_ratio(-10.0, 0.0, 100.0) - 0.0).abs() < 1e-6);
        assert!((gauge_ratio(50.0, 0.0, 100.0) - 0.5).abs() < 1e-6);
        assert!((gauge_ratio(18.0, 0.0, 24.0) - 0.75).abs() < 1e-6);
        assert!((gauge_ratio(5.0, 10.0, 10.0) - 0.0).abs() < 1e-6);
        let (s, mid) = gauge_arc_angles(0.5);
        assert!((mid - 1.5 * PI).abs() < 1e-5, "50% must align to 12 o'clock top");
        let (_, full) = gauge_arc_angles(1.0);
        assert!(((full - s) - 1.5 * PI).abs() < 1e-5, "full sweep must span 270 degrees");
    }
}
