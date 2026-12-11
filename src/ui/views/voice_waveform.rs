//! Realtime voice message waveform visualizer.

use std::f32::consts::TAU;
use std::time::Instant;

use gpui::{
    App, Bounds, Corners, ElementId, IntoElement, Pixels, RenderOnce, Window, canvas, div, fill,
    point, prelude::*, px, size,
};
use kit::core::ActiveTheme;
use kit::primitives::slot_id;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceState {
    #[default]
    Idle,
    Speaking,
}

#[derive(IntoElement)]
pub struct VoiceWaveform {
    id: ElementId,
    state: VoiceState,
    bar_count: usize,
    samples: Option<Vec<f32>>,
    live_animate: bool,
    height: Pixels,
}

impl VoiceWaveform {
    pub fn new(id: impl Into<ElementId>, state: VoiceState) -> Self {
        Self {
            id: id.into(),
            state,
            bar_count: 28,
            samples: None,
            live_animate: true,
            height: px(24.0),
        }
    }

    pub fn bar_count(mut self, count: usize) -> Self {
        self.bar_count = count.clamp(8, 128);
        self
    }

    pub fn samples(mut self, samples: impl Into<Vec<f32>>) -> Self {
        self.samples = Some(samples.into());
        self
    }

    pub fn live_animate(mut self, live: bool) -> Self {
        self.live_animate = live;
        self
    }

    pub fn height(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }
}

pub fn resample_waveform_bars(samples: &[f32], bar_count: usize) -> Vec<f32> {
    if bar_count == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0.08; bar_count];
    }
    let clean = |v: f32| -> f32 {
        if v.is_finite() {
            v.abs().clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    if samples.len() == 1 {
        return vec![clean(samples[0]); bar_count];
    }
    if bar_count == 1 {
        let sum: f32 = samples.iter().copied().map(clean).sum();
        return vec![(sum / samples.len() as f32).clamp(0.0, 1.0)];
    }

    let n = samples.len();
    if n >= bar_count {
        let mut out = Vec::with_capacity(bar_count);
        for i in 0..bar_count {
            let start_f = (i as f32) * (n as f32) / (bar_count as f32);
            let end_f = ((i + 1) as f32) * (n as f32) / (bar_count as f32);
            let i0 = (start_f.floor() as usize).min(n - 1);
            let i1 = (end_f.ceil() as usize).clamp(i0 + 1, n);
            let mut acc = 0.0f32;
            let mut count = 0usize;
            for &s in &samples[i0..i1] {
                acc += clean(s);
                count += 1;
            }
            let avg = if count > 0 { acc / count as f32 } else { 0.0 };
            out.push(avg.clamp(0.0, 1.0));
        }
        out
    } else {
        let mut out = Vec::with_capacity(bar_count);
        let max_idx = (n - 1) as f32;
        for i in 0..bar_count {
            let pos = (i as f32 / (bar_count - 1) as f32) * max_idx;
            let lo = (pos.floor() as usize).min(n - 1);
            let hi = (lo + 1).min(n - 1);
            let frac = pos - lo as f32;
            let v = clean(samples[lo]) * (1.0 - frac) + clean(samples[hi]) * frac;
            out.push(v.clamp(0.0, 1.0));
        }
        out
    }
}

pub fn synthesize_waveform_bars(bar_count: usize, phase_secs: f32) -> Vec<f32> {
    if bar_count == 0 {
        return Vec::new();
    }
    let t = if phase_secs.is_finite() {
        phase_secs
    } else {
        0.0
    };
    let denom = (bar_count.saturating_sub(1)).max(1) as f32;

    (0..bar_count)
        .map(|i| {
            let u = i as f32 / denom;
            let center_dist = (u - 0.5) * 2.0;
            let envelope = (1.0 - center_dist * center_dist * 0.72).clamp(0.18, 1.0);
            let cadence = ((t * 2.7).sin() * 0.35 + (t * 6.1).cos() * 0.25 + 0.65).clamp(0.22, 1.0);
            let f1 = (u * TAU * 3.0 - t * 6.4).sin().abs();
            let f2 = (u * TAU * 6.5 + t * 9.8).cos().abs();
            (0.12 + (f1 * 0.62 + f2 * 0.38) * cadence * envelope * 0.88).clamp(0.10, 1.0)
        })
        .collect()
}

impl RenderOnce for VoiceWaveform {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bar_count = self.bar_count.clamp(8, 128);
        let should_animate = self.live_animate && self.state != VoiceState::Idle;

        let epoch_state =
            window.use_keyed_state(slot_id(&self.id, "wave-epoch"), cx, |_, _| Instant::now());

        let phase_secs = if should_animate {
            window.request_animation_frame();
            Instant::now()
                .saturating_duration_since(*epoch_state.read(cx))
                .as_secs_f32()
        } else {
            0.35
        };

        let bars: Vec<f32> = match (&self.samples, self.state) {
            (None, VoiceState::Idle) => vec![0.08; bar_count],
            (Some(buf), state) => {
                let base = resample_waveform_bars(buf, bar_count);
                if should_animate && state != VoiceState::Idle {
                    let carrier = synthesize_waveform_bars(bar_count, phase_secs);
                    base.into_iter()
                        .zip(carrier)
                        .map(|(b, c)| (b * 0.65 + c * 0.35).clamp(0.06, 1.0))
                        .collect()
                } else {
                    base
                }
            }
            (None, _) => synthesize_waveform_bars(bar_count, phase_secs),
        };

        let bar_color = theme.muted_foreground;
        let peak_color = theme.primary;
        let track_baseline = theme.border.opacity(0.45);

        let wave_canvas = canvas(
            move |bounds: Bounds<Pixels>, _window, _cx| bounds,
            move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx: &mut App| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 2.0 || h <= 2.0 || bars.is_empty() {
                    return;
                }

                let n = bars.len();
                let origin_x = f32::from(bounds.origin.x);
                let center_y = f32::from(bounds.origin.y) + h * 0.5;

                let line_h = px(1.0);
                let line_r = (bounds.size.width.min(line_h) * 0.5).max(px(0.0));
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(bounds.origin.x, px(center_y - 0.5)),
                            size: size(bounds.size.width, line_h),
                        },
                        track_baseline,
                    )
                    .corner_radii(Corners::all(line_r)),
                );

                let slot_w = w / n as f32;
                let gap = (slot_w * 0.34).clamp(1.5, 5.0);
                let bar_w_f = (slot_w - gap).clamp(1.5, 10.0);
                let total_used = bar_w_f * n as f32 + gap * (n.saturating_sub(1)) as f32;
                let start_x = origin_x + ((w - total_used) * 0.5).max(0.0);
                let min_bar_h = 4.0_f32.min(h * 0.25);
                let max_bar_h = (h - 4.0).max(min_bar_h);

                for (idx, &amp) in bars.iter().enumerate() {
                    let clamped = if amp.is_finite() {
                        amp.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let bar_h_f =
                        (min_bar_h + (max_bar_h - min_bar_h) * clamped).clamp(min_bar_h, h);
                    let x = start_x + idx as f32 * (bar_w_f + gap);
                    let y = center_y - bar_h_f * 0.5;

                    let bar_w = px(bar_w_f);
                    let bar_h = px(bar_h_f);
                    let capsule_r = (bar_w.min(bar_h) * 0.5).max(px(0.0));
                    let quad_bounds = Bounds::new(point(px(x), px(y)), size(bar_w, bar_h));

                    let color = if clamped > 0.68 {
                        peak_color
                    } else {
                        bar_color.opacity((0.52 + clamped * 0.48).clamp(0.35, 1.0))
                    };

                    window
                        .paint_quad(fill(quad_bounds, color).corner_radii(Corners::all(capsule_r)));
                }
            },
        )
        .w_full()
        .h(self.height);

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .child(wave_canvas)
            .into_any_element()
    }
}
