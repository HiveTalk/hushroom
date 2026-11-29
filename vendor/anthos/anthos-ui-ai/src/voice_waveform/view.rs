use std::sync::Arc;
use std::time::Instant;

use anthos_core::ActiveTheme;
use anthos_primitives::slot_id;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, ClickEvent, Corners, ElementId,
    IntoElement, Pixels, RenderOnce, SharedString, Window,
};

use super::dsp::{resample_waveform_bars, synthesize_waveform_bars, VoiceState};
use super::hud::{render_voice_hud, VoiceHudParams};

pub(super) type MuteToggleCallback = Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>;
pub(super) type EndSessionCallback = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Realtime AI voice waveform visualizer with optional full-duplex HUD chrome.
#[derive(IntoElement)]
pub struct VoiceWaveform {
    id: ElementId,
    state: VoiceState,
    bar_count: usize,
    samples: Option<Vec<f32>>,
    muted: bool,
    live_animate: bool,
    height: Pixels,
    show_hud: bool,
    elapsed_label: Option<SharedString>,
    session_label: Option<SharedString>,
    on_toggle_mute: Option<MuteToggleCallback>,
    on_end_session: Option<EndSessionCallback>,
}

impl VoiceWaveform {
    pub fn new(id: impl Into<ElementId>, state: VoiceState) -> Self {
        Self {
            id: id.into(),
            state,
            bar_count: 48,
            samples: None,
            muted: false,
            live_animate: true,
            height: px(64.0),
            show_hud: false,
            elapsed_label: None,
            session_label: None,
            on_toggle_mute: None,
            on_end_session: None,
        }
    }

    /// Number of vertical capsule bars rendered across the stage (`8..=128`, default `48`).
    pub fn bar_count(mut self, count: usize) -> Self {
        self.bar_count = count.clamp(8, 128);
        self
    }

    /// Explicit PCM/envelope sample buffer (`0.0..=1.0`). When provided and `live_animate`
    /// is `false`, renders deterministic resampled bars; when `live_animate` is `true` and
    /// active, modulates the resampled profile with gentle live motion.
    pub fn samples(mut self, samples: impl Into<Vec<f32>>) -> Self {
        self.samples = Some(samples.into());
        self
    }

    /// Whether microphone capture is muted (suppresses live animation & dims bars).
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// Enables continuous `request_animation_frame` synthesis while active & unmuted.
    pub fn live_animate(mut self, live: bool) -> Self {
        self.live_animate = live;
        self
    }

    /// Height of the capsule waveform canvas viewport (default `64px`).
    pub fn height(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// Wraps the waveform canvas in a `shadcn/ui` v4 voice session HUD card with state badge,
    /// elapsed timer, mute button, and end-session trigger.
    pub fn show_hud(mut self, show: bool) -> Self {
        self.show_hud = show;
        self
    }

    /// Monospace elapsed call timer readout (`"01:24"`).
    pub fn elapsed_label(mut self, elapsed: impl Into<SharedString>) -> Self {
        self.elapsed_label = Some(elapsed.into());
        self
    }

    /// Optional voice model / persona title shown in the HUD header (`"gpt-4o-realtime · Alloy"`).
    pub fn session_label(mut self, label: impl Into<SharedString>) -> Self {
        self.session_label = Some(label.into());
        self
    }

    /// Callback invoked with the next `muted` boolean when the HUD mute button is clicked.
    pub fn on_toggle_mute(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_mute = Some(Arc::new(handler));
        self
    }

    /// Callback invoked when the HUD end-session button is clicked.
    pub fn on_end_session(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_end_session = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for VoiceWaveform {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bar_count = self.bar_count.clamp(8, 128);
        let should_animate =
            self.live_animate && self.state != VoiceState::Idle && !self.muted;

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

        let bars: Vec<f32> = match (&self.samples, self.muted, self.state) {
            (None, true, _) | (None, _, VoiceState::Idle) => {
                vec![0.08; bar_count]
            }
            (Some(buf), true, _) => resample_waveform_bars(buf, bar_count)
                .into_iter()
                .map(|v| (v * 0.22).max(0.06))
                .collect(),
            (Some(buf), false, state) => {
                let base = resample_waveform_bars(buf, bar_count);
                if should_animate {
                    let carrier = synthesize_waveform_bars(state, bar_count, phase_secs, false);
                    base.into_iter()
                        .zip(carrier)
                        .map(|(b, c)| (b * 0.65 + c * 0.35).clamp(0.06, 1.0))
                        .collect()
                } else {
                    base
                }
            }
            (None, false, state) => {
                synthesize_waveform_bars(state, bar_count, phase_secs, false)
            }
        };

        let bar_color = self.state.bar_accent(self.muted, &theme);
        let peak_color = match (self.muted, self.state) {
            (true, _) | (_, VoiceState::Idle) => bar_color,
            (false, VoiceState::Listening) => theme.status_success(),
            (false, VoiceState::Thinking) => theme.status_warning(),
            (false, VoiceState::Speaking) => theme.primary,
        };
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

                // Subtle center baseline rule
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

                    window.paint_quad(
                        fill(quad_bounds, color).corner_radii(Corners::all(capsule_r)),
                    );
                }
            },
        )
        .w_full()
        .h(self.height);

        if !self.show_hud {
            return div()
                .id(self.id)
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .child(wave_canvas)
                .into_any_element();
        }

        render_voice_hud(
            VoiceHudParams {
                id: self.id,
                state: self.state,
                bar_count,
                muted: self.muted,
                bar_color,
                session_label: self.session_label,
                elapsed_label: self.elapsed_label,
                on_toggle_mute: self.on_toggle_mute,
                on_end_session: self.on_end_session,
                wave_canvas: wave_canvas.into_any_element(),
            },
            &theme,
        )
    }
}
