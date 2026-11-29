use super::*;

#[test]
fn snapshot_is_isolated_and_anchors_survive_concurrent_edits() {
    let mut buf = CodeBuffer::new("fn alpha() {}\nfn beta() {}\nfn gamma() {}\n");
    let initial_snap = buf.snapshot();

    let beta_offset = initial_snap.text().find("fn beta").expect("beta present");
    let beta_end = beta_offset + "fn beta() {}".len();
    let beta_range = buf.anchor_before(beta_offset)..buf.anchor_after(beta_end);

    buf.edit_transactional([(
        0..0,
        "// Header comment line 1\n// Header comment line 2\n// Header comment line 3\n",
    )]);

    assert_eq!(
        initial_snap.text(),
        "fn alpha() {}\nfn beta() {}\nfn gamma() {}\n"
    );

    let updated_snap = buf.snapshot();
    let resolved = beta_range.to_offset(&updated_snap);
    assert_eq!(&updated_snap.text()[resolved], "fn beta() {}");
    assert_eq!(beta_range.start.to_point(&updated_snap).row, 4);
}

#[test]
fn replace_unique_exact_rejects_ambiguous_targets_and_supports_atomic_undo_redo() {
    let mut buf = CodeBuffer::new(
        "fn a() -> Result<(), ()> {\n    Ok(())\n}\n\nfn b() -> Result<(), ()> {\n    Ok(())\n}\n",
    );

    let err = buf
        .replace_unique_exact("    Ok(())", "    Err(())")
        .expect_err("duplicate snippet must fail ambiguity check");
    assert_eq!(
        err,
        EditMatchError::Ambiguous {
            match_count_at_least: 2
        }
    );

    let anchor_range = buf
        .replace_unique_exact(
            "fn b() -> Result<(), ()> {\n    Ok(())\n}",
            "fn b() -> Result<(), ()> {\n    Err(())\n}",
        )
        .expect("disambiguated edit succeeds");

    let after_edit = buf.snapshot();
    assert!(after_edit.text().contains("fn a() -> Result<(), ()> {\n    Ok(())\n}"));
    assert_eq!(
        &after_edit.text()[anchor_range.to_offset(&after_edit)],
        "fn b() -> Result<(), ()> {\n    Err(())\n}"
    );

    assert!(buf.undo());
    assert!(!buf.text().contains("Err(())"));
    assert!(buf.redo());
    assert!(buf.text().contains("Err(())"));
}

#[test]
fn crlf_windows_line_endings_normalize_in_rope_and_round_trip_to_disk() {
    let raw_crlf = "use std::io;\r\n\r\nfn main() {\r\n    println!(\"hi\");\r\n}\r\n";
    let mut buf = CodeBuffer::new(raw_crlf);

    assert_eq!(buf.line_ending(), LineEnding::Windows);
    assert!(!buf.text().contains('\r'), "internal Rope must stay LF-normalized");
    assert_eq!(buf.to_disk_string(), raw_crlf);

    buf.replace_unique_exact("println!(\"hi\");", "println!(\"anthos\");")
        .expect("edit crlf buffer");
    assert_eq!(
        buf.to_disk_string(),
        "use std::io;\r\n\r\nfn main() {\r\n    println!(\"anthos\");\r\n}\r\n"
    );
}

#[test]
fn read_numbered_lines_streams_1_based_cat_n_slices_and_branch_is_isolated() {
    let base = CodeBuffer::new("line one\nline two\nline three\nline four\n");
    let numbered = base.read_numbered_lines(Some(2), Some(3));
    assert_eq!(numbered, "     2\tline two\n     3\tline three\n");

    let mut staged = base.branch();
    staged
        .replace_unique_exact("line two", "line two (staged by agent)")
        .expect("staged edit");
    assert!(base.text().contains("line two\n"));
    assert!(staged.text().contains("line two (staged by agent)\n"));
}

#[test]
fn dirty_tracking_resolves_undo_map_and_mark_saved_without_byte_scans() {
    let mut buf = CodeBuffer::new("pub fn check() -> usize {\n    1\n}\n");
    assert!(!buf.is_dirty());
    assert!(!buf.can_undo());

    buf.replace_unique_exact("    1", "    42").expect("edit");
    assert!(buf.is_dirty());
    assert!(buf.can_undo());
    assert_eq!(buf.saved_snapshot().text(), "pub fn check() -> usize {\n    1\n}\n");

    let undo_cur = buf.undo_with_cursor().expect("undo");
    assert!(undo_cur <= buf.len());
    assert!(!buf.is_dirty(), "undoing back to saved state clears dirty flag via UndoMap");
    assert!(buf.can_redo());

    let _ = buf.redo_with_cursor().expect("redo");
    assert!(buf.is_dirty());
    buf.mark_saved();
    assert!(!buf.is_dirty());
    assert_eq!(buf.saved_snapshot().text(), "pub fn check() -> usize {\n    42\n}\n");
}
