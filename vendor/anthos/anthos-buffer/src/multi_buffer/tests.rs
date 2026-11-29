//! Unit tests for `SumTree`-backed [`MultiBuffer`] (`O(log N)` virtual row seeks, CRDT
//! [`Anchor`] tracking across upstream/interior edits, excerpt coalescing, and [`BufferStore`]
//! write-through mutations).

use std::path::Path;
use std::sync::Arc;

use anthos_contracts::{MemoryFs, WorkspaceFs};

use crate::code_buffer::{CodeBuffer, Point, ToOffset};
use crate::multi_buffer::{ExcerptRangeSpec, MultiBuffer, MultiBufferRow};
use crate::store::{BufferMutationResult, BufferStore};

#[test]
fn coalesces_overlapping_ranges_and_seeks_virtual_rows_across_many_files() {
    let fs = Arc::new(MemoryFs::new());
    let root = Path::new("/ws");
    for file_idx in 0..32 {
        let mut content = String::new();
        for line_no in 1..=20 {
            content.push_str(&format!("file_{file_idx:02}_line_{line_no:02}\n"));
        }
        let abs = root.join(format!("src/mod_{file_idx:02}.rs"));
        fs.write_atomic(&abs, content.as_bytes()).unwrap();
    }

    let store = BufferStore::with_fs(fs);
    // File 0 gets two overlapping ranges (lines 3..5 and 5..7 with context=1 -> coalesced into 2..8!).
    let mut specs = vec![
        ExcerptRangeSpec::new("src/mod_00.rs", 3, 5),
        ExcerptRangeSpec::new("src/mod_00.rs", 5, 7),
    ];
    for file_idx in 1..32 {
        specs.push(ExcerptRangeSpec::new(
            format!("src/mod_{file_idx:02}.rs"),
            10,
            10,
        ));
    }

    let mb = MultiBuffer::from_file_ranges(&store, root, &specs, 1, 1024 * 1024);
    assert_eq!(mb.excerpt_count(), 32, "overlapping ranges in mod_00 must coalesce");

    let metas = mb.excerpts();
    assert_eq!(metas[0].rel_path, "src/mod_00.rs");
    assert_eq!(metas[0].start_line_1based, 2);
    assert_eq!(metas[0].end_line_1based, 8);
    assert_eq!(metas[0].line_count, 7);

    // Row 0 = header for mod_00; rows 1..=7 = lines 2..=8 of mod_00.
    assert!(matches!(
        mb.row_to_location(0),
        Some(MultiBufferRow::ExcerptHeader {
            ref rel_path,
            start_line_1based: 2,
            end_line_1based: 8,
            ..
        }) if rel_path == "src/mod_00.rs"
    ));
    assert_eq!(
        mb.row_to_location(1),
        Some(MultiBufferRow::BufferLine {
            excerpt_id: metas[0].id,
            rel_path: "src/mod_00.rs".into(),
            file_line_1based: 2,
            text: "file_00_line_02".into(),
        })
    );

    // Every subsequent file has 1 header + 3 lines (9..=11) = 4 virtual rows.
    // File 31 starts at 8 + 30 * 4 = 128.
    assert_eq!(mb.total_rows(), 8 + 31 * 4);
    assert!(matches!(
        mb.row_to_location(128),
        Some(MultiBufferRow::ExcerptHeader {
            ref rel_path,
            start_line_1based: 9,
            end_line_1based: 11,
            ..
        }) if rel_path == "src/mod_31.rs"
    ));
    assert_eq!(
        mb.row_to_location(130),
        Some(MultiBufferRow::BufferLine {
            excerpt_id: metas[31].id,
            rel_path: "src/mod_31.rs".into(),
            file_line_1based: 10,
            text: "file_31_line_10".into(),
        })
    );
    assert_eq!(mb.row_to_location(mb.total_rows()), None);

    let slice = mb.rows_in_range(6, 11);
    assert_eq!(slice.len(), 5);
    assert_eq!(slice[0].0, 6);
    assert_eq!(slice[4].0, 10);
}

#[test]
fn anchors_track_upstream_and_interior_buffer_edits_without_drifting() {
    let mut buf = CodeBuffer::new("l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\n");
    let mut mb = MultiBuffer::from_snapshots(
        vec![("crates/lib.rs".into(), buf.snapshot(), 4, 6)],
        0,
        true,
    );
    assert_eq!(mb.excerpts()[0].start_line_1based, 4);
    assert_eq!(mb.excerpts()[0].end_line_1based, 6);
    assert_eq!(mb.total_rows(), 4); // 1 header + 3 lines

    // Insert 2 new lines at the very top of `buf` (upstream of excerpt 4..=6).
    buf.edit_transactional([(0..0, "pre_a\npre_b\n")]);
    assert!(mb.sync_buffer_snapshot("crates/lib.rs", buf.snapshot()));

    let meta_after_upstream = &mb.excerpts()[0];
    assert_eq!(meta_after_upstream.start_line_1based, 6);
    assert_eq!(meta_after_upstream.end_line_1based, 8);
    assert_eq!(
        mb.row_to_location(1),
        Some(MultiBufferRow::BufferLine {
            excerpt_id: meta_after_upstream.id,
            rel_path: "crates/lib.rs".into(),
            file_line_1based: 6,
            text: "l4".into(),
        })
    );

    // Now insert an extra line INSIDE the excerpt (right after `l5` on row 6).
    let snap = buf.snapshot();
    let mid_off = Point::new(6, snap.line_len(6)).to_offset(&snap);
    buf.edit_transactional([(mid_off..mid_off, "\nl5_inserted")]);
    assert!(mb.sync_buffer_snapshot("crates/lib.rs", buf.snapshot()));

    let meta_after_interior = &mb.excerpts()[0];
    assert_eq!(meta_after_interior.start_line_1based, 6);
    assert_eq!(meta_after_interior.end_line_1based, 9);
    assert_eq!(meta_after_interior.line_count, 4);
    assert_eq!(mb.total_rows(), 5);
}

#[test]
fn expand_excerpt_coalesces_neighbors_and_writes_through_buffer_store() {
    let fs = Arc::new(MemoryFs::new());
    let root = Path::new("/ws");
    let abs = root.join("src/app.rs");
    fs.write_atomic(
        &abs,
        b"fn a() {}\r\nfn b() {}\r\nfn c() {}\r\nfn d() {}\r\nfn e() {}\r\nfn f() {}\r\n",
    )
    .unwrap();

    let store = BufferStore::with_fs(fs.clone());
    let specs = vec![
        ExcerptRangeSpec::new("src/app.rs", 1, 2),
        ExcerptRangeSpec::new("src/app.rs", 5, 6),
    ];
    let mut mb = MultiBuffer::from_file_ranges(&store, root, &specs, 0, 1024 * 1024);
    assert_eq!(mb.excerpt_count(), 2);

    let first_id = mb.excerpts()[0].id;
    // Stage an inline replacement in CoBuilder mode (`allow_disk_write = false`).
    let staged_res = mb
        .edit_excerpt_line(
            &store,
            root,
            first_id,
            2,
            "fn b_updated() {}\nfn b_extra_helper() {}",
            false,
            1024 * 1024,
        )
        .unwrap();
    assert!(matches!(staged_res, BufferMutationResult::Staged { .. }));

    // Because `ReplaceLine` inserted 2 lines where 1 stood, excerpt 0 grew from 2 -> 3 lines
    // AND excerpt 1 automatically shifted from lines 5..=6 -> 6..=7!
    let metas = mb.excerpts();
    assert_eq!(metas[0].start_line_1based, 1);
    assert_eq!(metas[0].end_line_1based, 3);
    assert_eq!(metas[1].start_line_1based, 6);
    assert_eq!(metas[1].end_line_1based, 7);

    // Expanding excerpt 0 downward by 3 lines bridges lines 1..=6 with 6..=7 -> coalesces into 1 excerpt!
    assert!(mb.expand_excerpt(first_id, 0, 3));
    assert_eq!(mb.excerpt_count(), 1);
    assert_eq!(mb.excerpts()[0].start_line_1based, 1);
    assert_eq!(mb.excerpts()[0].end_line_1based, 7);

    // Commit another edit with `allow_disk_write = true` and verify CRLF preservation on disk.
    let disk_res = mb
        .edit_excerpt_line(
            &store,
            root,
            first_id,
            1,
            "fn a_final() {}",
            true,
            1024 * 1024,
        )
        .unwrap();
    assert!(matches!(disk_res, BufferMutationResult::WrittenToDisk { .. }));
    let (disk_raw, _) = fs.read_text_lossless(&abs, 1024 * 1024).unwrap();
    assert!(disk_raw.starts_with("fn a_final() {}\r\nfn b_updated() {}\r\n"));
}
