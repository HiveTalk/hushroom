use super::*;

#[test]
fn clamp_norm_point_bounds_and_sanitizes_non_finite_coords() {
    assert_eq!(clamp_norm_point((0.25, 0.75)), (0.25, 0.75));
    assert_eq!(clamp_norm_point((-0.4, 1.8)), (0.0, 1.0));
    assert_eq!(clamp_norm_point((f32::NAN, 0.5)), (0.0, 0.5));
    assert_eq!(
        clamp_norm_point((f32::NEG_INFINITY, f32::INFINITY)),
        (0.0, 1.0)
    );
}

#[test]
fn lerp_cursor_pos_interpolates_smoothly_and_clamps_progress() {
    let a = (0.10, 0.20);
    let b = (0.90, 0.60);

    let start = lerp_cursor_pos(a, b, 0.0);
    assert!((start.0 - 0.10).abs() < 1e-5);
    assert!((start.1 - 0.20).abs() < 1e-5);

    let mid = lerp_cursor_pos(a, b, 0.5);
    assert!((mid.0 - 0.50).abs() < 1e-5);
    assert!((mid.1 - 0.40).abs() < 1e-5);

    let end = lerp_cursor_pos(a, b, 1.0);
    assert!((end.0 - 0.90).abs() < 1e-5);
    assert!((end.1 - 0.60).abs() < 1e-5);

    // Out-of-range and NaN t values clamp safely
    assert_eq!(lerp_cursor_pos(a, b, -2.0), a);
    assert_eq!(lerp_cursor_pos(a, b, 3.5), b);
    assert_eq!(lerp_cursor_pos(a, b, f32::NAN), a);
}

#[test]
fn clamp_norm_rect_keeps_selection_within_unit_stage() {
    let r = clamp_norm_rect((0.75, 0.80, 0.50, 0.40));
    assert!((r.0 - 0.75).abs() < 1e-5);
    assert!((r.1 - 0.80).abs() < 1e-5);
    assert!((r.2 - 0.25).abs() < 1e-5);
    assert!((r.3 - 0.20).abs() < 1e-5);
    assert!(PeerKind::Agent.is_agent());
    assert!(!PeerKind::Human.is_agent());
}
