use super::*;

#[test]
fn deduplicates_micro_jitter_points_and_tracks_undo_clear() {
    let mut st = InpaintMaskState::default();
    st.begin_stroke(0.2, 0.3);
    st.extend_stroke(0.2005, 0.3005); // skipped micro-jitter
    st.extend_stroke(0.45, 0.35);
    assert_eq!(st.strokes.len(), 1);
    assert_eq!(st.strokes[0].points_norm.len(), 2);
    assert!(st.coverage_percent() > 0.0);

    assert!(st.undo());
    assert_eq!(st.coverage_percent(), 0.0);
}

#[test]
fn eraser_stroke_reduces_mask_coverage() {
    let brush = MaskStroke::with_points([(0.2, 0.5), (0.8, 0.5)], 0.14, false);
    let erase = MaskStroke::with_points([(0.2, 0.5), (0.8, 0.5)], 0.14, true);
    let cov_before = estimate_mask_coverage(&[brush.clone()], 24, 16);
    let cov_after = estimate_mask_coverage(&[brush, erase], 24, 16);
    assert!(cov_before > 10.0);
    assert_eq!(cov_after, 0.0);
}
