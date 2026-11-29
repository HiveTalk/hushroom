use super::*;

#[test]
fn resample_handles_empty_zero_and_non_finite_inputs() {
    assert!(resample_waveform_bars(&[0.2, 0.8], 0).is_empty());
    assert_eq!(resample_waveform_bars(&[], 4), vec![0.0; 4]);

    let sanitized = resample_waveform_bars(&[f32::NAN, f32::INFINITY, -0.5, 2.4], 4);
    assert_eq!(sanitized.len(), 4);
    assert!((sanitized[0] - 0.0).abs() < 1e-5);
    assert!((sanitized[1] - 0.0).abs() < 1e-5);
    assert!((sanitized[2] - 0.5).abs() < 1e-5);
    assert!((sanitized[3] - 1.0).abs() < 1e-5);
}

#[test]
fn resample_downsamples_and_upsamples_monotonically() {
    let down = resample_waveform_bars(&[0.2, 0.4, 0.6, 0.8], 2);
    assert_eq!(down.len(), 2);
    assert!((down[0] - 0.3).abs() < 1e-4);
    assert!((down[1] - 0.7).abs() < 1e-4);

    let up = resample_waveform_bars(&[0.0, 1.0], 5);
    assert_eq!(up.len(), 5);
    assert!((up[0] - 0.0).abs() < 1e-5);
    assert!((up[2] - 0.5).abs() < 1e-5);
    assert!((up[4] - 1.0).abs() < 1e-5);
}

#[test]
fn voice_state_helpers_and_idle_synthesis_invariants() {
    assert!(!VoiceState::Idle.is_active());
    assert!(VoiceState::Listening.is_active());
    assert!(VoiceState::Thinking.is_active());
    assert!(VoiceState::Speaking.is_active());
    assert_eq!(VoiceState::ALL.len(), 4);

    let idle_bars = synthesize_waveform_bars(VoiceState::Idle, 32, 1.25, false);
    assert_eq!(idle_bars.len(), 32);
    assert!(idle_bars.iter().all(|&v| (v - 0.08).abs() < 1e-5));

    let muted_bars = synthesize_waveform_bars(VoiceState::Speaking, 24, 2.0, true);
    assert!(muted_bars.iter().all(|&v| (v - 0.08).abs() < 1e-5));

    let speaking = synthesize_waveform_bars(VoiceState::Speaking, 48, 0.6, false);
    assert_eq!(speaking.len(), 48);
    assert!(speaking.iter().all(|&v| (0.0..=1.0).contains(&v)));
    assert!(speaking.iter().copied().fold(0.0f32, f32::max) > 0.25);
}
