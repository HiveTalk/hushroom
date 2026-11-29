use std::f32::consts::TAU;

use anthos_core::Theme;
use anthos_icons::Lucide;
use anthos_ui::BadgeVariant;
use gpui::Hsla;

/// Realtime voice session turn state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum VoiceState {
    /// Standby / microphone inactive — zero animation frames requested.
    #[default]
    Idle,
    /// Capturing user microphone PCM stream.
    Listening,
    /// Model reasoning / tool synthesis before audio TTS playback begins.
    Thinking,
    /// Streaming assistant voice synthesis output.
    Speaking,
}

impl VoiceState {
    pub const ALL: [VoiceState; 4] = [
        Self::Idle,
        Self::Listening,
        Self::Thinking,
        Self::Speaking,
    ];

    /// Human-readable status badge label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Listening => "Listening",
            Self::Thinking => "Thinking",
            Self::Speaking => "Speaking",
        }
    }

    /// Descriptive subtitle shown in the voice session HUD.
    pub const fn status_hint(self, muted: bool) -> &'static str {
        if muted && !matches!(self, Self::Idle) {
            return "Microphone muted · audio input paused";
        }
        match self {
            Self::Idle => "Ready for full-duplex voice turn",
            Self::Listening => "Capturing live microphone input...",
            Self::Thinking => "Synthesizing reasoning & tool context...",
            Self::Speaking => "Streaming neural voice response...",
        }
    }

    /// True when the session is actively streaming or reasoning (`Listening`, `Thinking`, `Speaking`).
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Idle)
    }

    /// Semantic Lucide icon paired with each voice turn state.
    pub const fn icon(self) -> Lucide {
        match self {
            Self::Idle => Lucide::AudioLines,
            Self::Listening => Lucide::Mic,
            Self::Thinking => Lucide::Sparkles,
            Self::Speaking => Lucide::Volume2,
        }
    }

    /// Matching `anthos-ui` [`BadgeVariant`] for HUD status pills.
    pub const fn badge_variant(self) -> BadgeVariant {
        match self {
            Self::Idle => BadgeVariant::Secondary,
            Self::Listening => BadgeVariant::Success,
            Self::Thinking => BadgeVariant::Warning,
            Self::Speaking => BadgeVariant::Active,
        }
    }

    pub(super) fn bar_accent(self, muted: bool, theme: &Theme) -> Hsla {
        if muted {
            return theme.muted_foreground.opacity(0.42);
        }
        match self {
            Self::Idle => theme.muted_foreground.opacity(0.35),
            Self::Listening => theme.status_success(),
            Self::Thinking => theme.status_warning(),
            Self::Speaking => theme.status_active(),
        }
    }
}

/// Resamples an arbitrary PCM/envelope slice `samples` into `bar_count` normalized
/// `[0.0, 1.0]` bar amplitudes using area-weighted bucket averaging (or linear
/// upsampling when `samples.len() < bar_count`). Non-finite values sanitize to `0.0`.
pub fn resample_waveform_bars(samples: &[f32], bar_count: usize) -> Vec<f32> {
    if bar_count == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0.0; bar_count];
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

/// Synthesizes smooth harmonic capsule amplitudes in `[0.0, 1.0]` for `state` at `phase_secs`.
pub fn synthesize_waveform_bars(
    state: VoiceState,
    bar_count: usize,
    phase_secs: f32,
    muted: bool,
) -> Vec<f32> {
    if bar_count == 0 {
        return Vec::new();
    }
    if muted || matches!(state, VoiceState::Idle) {
        return vec![0.08; bar_count];
    }

    let t = if phase_secs.is_finite() { phase_secs } else { 0.0 };
    let denom = (bar_count.saturating_sub(1)).max(1) as f32;

    (0..bar_count)
        .map(|i| {
            let u = i as f32 / denom;
            // Symmetric bell window so center formants carry natural vocal energy
            let center_dist = (u - 0.5) * 2.0;
            let envelope = (1.0 - center_dist * center_dist * 0.72).clamp(0.18, 1.0);

            let raw = match state {
                VoiceState::Idle => 0.08,
                VoiceState::Listening => {
                    let w1 = (u * TAU * 2.2 - t * 4.6).sin() * 0.5 + 0.5;
                    let w2 = (u * TAU * 5.1 + t * 7.2).sin() * 0.5 + 0.5;
                    (0.14 + (w1 * 0.55 + w2 * 0.45) * 0.74 * envelope).clamp(0.08, 0.96)
                }
                VoiceState::Thinking => {
                    // Gentle traveling Gaussian pulse across the bar array
                    let sweep = (t * 0.85).fract();
                    let d1 = (u - sweep).abs();
                    let wrap_d = d1.min(1.0 - d1);
                    let pulse = (-wrap_d * wrap_d * 34.0).exp();
                    let breathe = (t * 3.1 + u * TAU).sin() * 0.06 + 0.16;
                    (breathe + pulse * 0.56).clamp(0.10, 0.78)
                }
                VoiceState::Speaking => {
                    // Rich multi-formant speech cadence
                    let cadence = ((t * 2.7).sin() * 0.35 + (t * 6.1).cos() * 0.25 + 0.65)
                        .clamp(0.22, 1.0);
                    let f1 = (u * TAU * 3.0 - t * 6.4).sin().abs();
                    let f2 = (u * TAU * 6.5 + t * 9.8).cos().abs();
                    (0.12 + (f1 * 0.62 + f2 * 0.38) * cadence * envelope * 0.88)
                        .clamp(0.10, 1.0)
                }
            };
            raw
        })
        .collect()
}
