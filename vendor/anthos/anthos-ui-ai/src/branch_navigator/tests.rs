use super::*;

#[test]
fn clamps_and_steps_sibling_branch_indices_safely() {
    assert_eq!(clamp_branch_index(0, 0), 0);
    assert_eq!(clamp_branch_index(9, 0), 0);
    assert_eq!(clamp_branch_index(2, 4), 2);
    assert_eq!(clamp_branch_index(99, 4), 3);

    // Non-wrapping bounds
    assert_eq!(step_branch_index(0, 4, -1, false), 0);
    assert_eq!(step_branch_index(0, 4, 1, false), 1);
    assert_eq!(step_branch_index(3, 4, 1, false), 3);
    assert_eq!(step_branch_index(2, 4, -2, false), 0);

    // Wrap-around modulo stepping
    assert_eq!(step_branch_index(0, 4, -1, true), 3);
    assert_eq!(step_branch_index(3, 4, 1, true), 0);
    assert_eq!(step_branch_index(1, 1, 1, true), 0);
    assert_eq!(step_branch_index(0, 0, 1, true), 0);
}

#[test]
fn formats_counter_and_tree_lineage_labels() {
    assert_eq!(format_branch_counter(0, 0), "0 / 0");
    assert_eq!(format_branch_counter(1, 4), "2 / 4");
    assert_eq!(format_branch_counter(99, 4), "4 / 4");

    assert_eq!(
        format_branch_tree_label(0, 0, 3, "Zero-Copy Arena"),
        "root / 1/3 · Zero-Copy Arena"
    );
    assert_eq!(
        format_branch_tree_label(2, 1, 3, "  Arc<RwLock> Pool  "),
        "fork-L2 / 2/3 · Arc<RwLock> Pool"
    );
    assert_eq!(format_branch_tree_label(1, 0, 2, "   "), "fork-L1 / 1/2");
}
