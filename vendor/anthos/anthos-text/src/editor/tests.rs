use std::time::Instant;

use super::{
    buffer_col_to_shaped_col, line_end_offset_in, line_range_at_in, next_boundary_in,
    next_word_boundary_in, offset_from_utf16_in, offset_to_utf16_in, previous_boundary_in,
    previous_word_boundary_in, shaped_col_to_buffer_col, smart_home_offset_in,
    splice_inlays_into_runs, word_range_at_in,
};
use crate::code_buffer::{CodeBuffer, Point};
use anthos_buffer::{InlayHintSpec, InlayKind, SnippetSession};
use gpui::{px, rgba, Font, FontWeight, TextRun};

#[test]
fn smart_home_word_and_line_ranges_operate_accurately() {
    let buf = CodeBuffer::new("fn alpha() {\n    let beta_gamma = 42;\n}\n");
    let snap = buf.snapshot();

    let row1_start = snap.point_to_offset(Point::new(1, 0));
    let row1_end = line_end_offset_in(&snap, row1_start + 2);
    assert_eq!(snap.offset_to_point(row1_end), Point::new(1, 24));

    // From column 0, smart Home jumps to first non-whitespace (col 4).
    let non_ws = smart_home_offset_in(&snap, row1_start);
    assert_eq!(non_ws, row1_start + 4);
    // From first non-whitespace, smart Home toggles back to column 0.
    assert_eq!(smart_home_offset_in(&snap, non_ws), row1_start);

    let w = word_range_at_in(&snap, row1_start + 10);
    let selected_word: String = snap.text_for_range(w).collect();
    assert_eq!(selected_word, "beta_gamma");

    let ln = line_range_at_in(&snap, row1_start + 6);
    let selected_line: String = snap.text_for_range(ln).collect();
    assert_eq!(selected_line, "    let beta_gamma = 42;\n");
}

#[test]
fn utf16_and_grapheme_boundaries_handle_astral_and_multibyte_codepoints() {
    let buf = CodeBuffer::new("let s = \"🦀 café\";\nnext_line();\n");
    let snap = buf.snapshot();
    let full = snap.text();
    let crab_byte = full.find('🦀').expect("crab");
    let after_crab = next_boundary_in(&snap, crab_byte);
    assert_eq!(after_crab, crab_byte + '🦀'.len_utf8());
    assert_eq!(previous_boundary_in(&snap, after_crab), crab_byte);

    // Crab takes 4 UTF-8 bytes and 2 UTF-16 code units.
    let u16_before = offset_to_utf16_in(&snap, crab_byte);
    let u16_after = offset_to_utf16_in(&snap, after_crab);
    assert_eq!(u16_after - u16_before, 2);
    assert_eq!(offset_from_utf16_in(&snap, u16_after), after_crab);
}

#[test]
fn hundred_thousand_line_buffer_navigation_and_edits_stay_sub_millisecond() {
    let mut seed = String::with_capacity(100_000 * 44);
    for i in 0..100_000 {
        seed.push_str("    let value_");
        seed.push_str(&i.to_string());
        seed.push_str(" = compute_step(i + 1);\n");
    }
    let mut buf = CodeBuffer::new(seed);
    assert_eq!(buf.line_count(), 100_001);

    let start = Instant::now();
    for step in 0..500u32 {
        let row = (step * 199) % 100_000;
        let snap = buf.snapshot();
        let off = snap.point_to_offset(Point::new(row, 8));
        let _ = previous_word_boundary_in(&snap, off);
        let _ = next_word_boundary_in(&snap, off);
        let _ = word_range_at_in(&snap, off);
        let _ = line_range_at_in(&snap, off);
        let u16_off = offset_to_utf16_in(&snap, off);
        assert_eq!(offset_from_utf16_in(&snap, u16_off), off);
    }
    // Interactive keystroke edit in the middle of a 100,000-line file + undo/redo:
    let mid_off = buf.snapshot().point_to_offset(Point::new(50_000, 4));
    buf.edit_interactive([(mid_off..mid_off, "// fast ")]);
    assert!(buf.is_dirty());
    let restored = buf.undo_with_cursor();
    assert!(restored.is_some());
    assert!(!buf.is_dirty());

    let elapsed = start.elapsed();
    assert!(
        elapsed.as_millis() < 250,
        "500 O(log N) queries + edit/undo on 100k-line CodeBuffer took {elapsed:?}"
    );
}

#[test]
fn display_projection_maps_inlay_and_ghost_columns_bidirectionally_and_splices_runs() {
    let raw_line = "let x = foo(1);";
    let inlays = vec![
        InlayHintSpec {
            point: Point::new(0, 5),
            label: ": i32".into(),
            kind: InlayKind::Type,
            padding_left: false,
            padding_right: false,
        },
        InlayHintSpec {
            point: Point::new(0, 12),
            label: "count:".into(),
            kind: InlayKind::Parameter,
            padding_left: false,
            padding_right: true,
        },
        InlayHintSpec {
            point: Point::new(0, 15),
            label: " // next".into(),
            kind: InlayKind::EditPredictionGhost,
            padding_left: false,
            padding_right: false,
        },
    ];

    // Before `x`: shaped == buffer
    assert_eq!(buffer_col_to_shaped_col(4, raw_line.len(), &inlays), 4);
    // At col 5 (Type hint at col 5): cursor sits AFTER `: i32` (len 5)
    assert_eq!(buffer_col_to_shaped_col(5, raw_line.len(), &inlays), 10);
    // At col 15 (EditPredictionGhost at col 15): cursor stays BEFORE ghost text
    assert_eq!(
        buffer_col_to_shaped_col(15, raw_line.len(), &inlays),
        15 + 5 + 7
    );
    // Click inside Type inlay (`5..10`) snaps cleanly back to buffer column `5`
    assert_eq!(shaped_col_to_buffer_col(7, raw_line.len(), &inlays), 5);
    // Click inside trailing fold badge / ghost snaps to `raw_line.len()`
    assert_eq!(
        shaped_col_to_buffer_col(999, raw_line.len(), &inlays),
        raw_line.len() as u32
    );

    let font = Font {
        family: "Cascadia Code".into(),
        features: Default::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: gpui::FontStyle::Normal,
    };
    let fg = rgba(0xffffffff).into();
    let inlay_fg = rgba(0xaaaaaaee).into();
    let inlay_bg = rgba(0x33333388).into();
    let ghost_fg = rgba(0x888888aa).into();
    let base_runs = vec![
        TextRun {
            len: 4,
            font: font.clone(),
            color: fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        },
        TextRun {
            len: raw_line.len() - 4,
            font: font.clone(),
            color: fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        },
    ];
    let (proj_text, proj_runs) = splice_inlays_into_runs(
        raw_line,
        &base_runs,
        &inlays,
        Some(" ⋯ 3 lines"),
        &font,
        fg,
        inlay_fg,
        inlay_bg,
        ghost_fg,
    );
    assert_eq!(
        proj_text,
        "let x: i32 = foo(count: 1); // next ⋯ 3 lines"
    );
    assert_eq!(
        proj_runs.iter().map(|r| r.len).sum::<usize>(),
        proj_text.len()
    );
    assert!(proj_runs
        .iter()
        .any(|r| r.font.style == gpui::FontStyle::Italic));
    let _ = px(1.0);
}

#[test]
fn vim_normal_mode_movement_and_snippet_tabstops_preserve_buffer() {
    let mut buf = CodeBuffer::new("");
    let (mut sess, first) = SnippetSession::insert(&mut buf, 0..0, "fn ${1:name}() {\n    $0\n}");
    assert_eq!(buf.snapshot().text_for_range(first).collect::<String>(), "name");

    let mut vim = anthos_buffer::VimState::default();
    let line2_cur = buf.snapshot().text().find("    ").unwrap_or(0) + 2;
    let move_left = vim.handle_key("h", false, &mut buf, line2_cur, line2_cur..line2_cur, None);
    assert_eq!(move_left, Some(anthos_buffer::VimEffect::MoveCursor(line2_cur - 1)));
    let move_down = vim.handle_key("j", false, &mut buf, 1, 1..1, None);
    assert!(matches!(move_down, Some(anthos_buffer::VimEffect::MoveCursor(_))));
    assert!(buf.snapshot().text().starts_with("fn name()"));

    let next_stop = sess.next_tabstop(&buf.snapshot()).expect("second tabstop");
    assert_eq!(next_stop.start, next_stop.end);
}
