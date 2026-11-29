use super::*;

#[test]
fn chunks_candidates_into_bounded_rows() {
    assert_eq!(chunk_grid_ranges(5, 2), vec![(0, 2), (2, 4), (4, 5)]);
    assert_eq!(chunk_grid_ranges(4, 2), vec![(0, 2), (2, 4)]);
    assert!(chunk_grid_ranges(0, 3).is_empty());
}

#[test]
fn clamps_step_progress_and_derives_deterministic_seed_composition() {
    assert_eq!(
        GenerationStatus::Generating {
            step: 14,
            total_steps: 28
        }
        .progress_ratio(),
        0.5
    );
    assert_eq!(
        GenerationStatus::Generating {
            step: 99,
            total_steps: 28
        }
        .progress_ratio(),
        1.0
    );
    let a = derive_seed_composition(42_109);
    let b = derive_seed_composition(42_109);
    let c = derive_seed_composition(99_001);
    assert_eq!(a, b);
    assert_ne!(a.sun_x, c.sun_x);
}
