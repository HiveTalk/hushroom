use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use anthos_graph::codec::WireCodec;
use anthos_graph::{
    append_wal_deltas, compact_graph_wal, load_graph, save_graph, Graph, ShapeKind, ShapeRect,
    WAL_FILE,
};

fn temp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("anthos_wal_test_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn wal_1000_edits_survives_crash_and_compacts() {
    let dir = temp_dir("1k");
    let mut g = Graph::new();
    let page = g.page("Log").unwrap();
    save_graph(&dir, &g).unwrap();

    let mut deltas = Vec::with_capacity(1000);
    for i in 0..1000 {
        let (_, delta) = g.observe_delta(|gr| {
            gr.append_block(page, &format!("item #{i} on [[Topic {}]]", i % 7)).unwrap()
        });
        deltas.push(delta);
    }
    append_wal_deltas(&dir, &deltas).unwrap();
    assert!(dir.join(WAL_FILE).exists());

    let reloaded = load_graph(&dir).unwrap();
    assert_eq!(reloaded.outline(reloaded.page_by_name("Log").unwrap(), true).len(), g.outline(page, true).len());
    for i in [0usize, 42, 511, 999] {
        let needle = format!("item #{i}");
        assert!(!reloaded.run_query(&format!("\"{needle}\"")).unwrap().is_empty());
    }

    compact_graph_wal(&dir, &g).unwrap();
    assert!(!dir.join(WAL_FILE).exists());
    let after_compact = load_graph(&dir).unwrap();
    assert_eq!(after_compact.outline(after_compact.page_by_name("Log").unwrap(), true).len(), g.outline(page, true).len());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn torn_tail_wal_is_ignored_cleanly() {
    let dir = temp_dir("torn");
    let mut g = Graph::new();
    let page = g.page("Inbox").unwrap();
    save_graph(&dir, &g).unwrap();

    let (_, delta) = g.observe_delta(|gr| gr.append_block(page, "valid persisted block").unwrap());
    append_wal_deltas(&dir, &[delta]).unwrap();
    let mut f = OpenOptions::new().append(true).open(dir.join(WAL_FILE)).unwrap();
    f.write_all(b"AWL1\x20\x00\x00\x00\xff\xff\xff\xff\x00\x00").unwrap();
    drop(f);

    let reloaded = load_graph(&dir).unwrap();
    let hits = reloaded.run_query("\"valid persisted block\"").unwrap();
    assert_eq!(hits.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn v1_snapshot_decodes_cleanly() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"ANTB");
    1u8.encode_to(&mut bytes);
    1u32.encode_to(&mut bytes);
    100u32.encode_to(&mut bytes);
    0x1111_2222_3333_4444u64.encode_to(&mut bytes);
    0x5555_6666_7777_8888u64.encode_to(&mut bytes);
    "Legacy Page".to_string().encode_to(&mut bytes);
    true.encode_to(&mut bytes);
    "legacy page".to_string().encode_to(&mut bytes);
    false.encode_to(&mut bytes);
    false.encode_to(&mut bytes);
    "a".to_string().encode_to(&mut bytes);
    false.encode_to(&mut bytes);
    false.encode_to(&mut bytes);
    Vec::<u32>::new().encode_to(&mut bytes);
    Vec::<u32>::new().encode_to(&mut bytes);
    0u32.encode_to(&mut bytes);
    1u64.encode_to(&mut bytes);
    2u64.encode_to(&mut bytes);

    let g = Graph::decode(&bytes).unwrap();
    let n = g.node(100).expect("decoded legacy node");
    assert_eq!(n.title, "Legacy Page");
    assert!(!n.auto_created);
}

#[test]
fn auto_created_gc_preserves_explicit_pages() {
    let mut g = Graph::new();
    let explicit = g.page("Explicit Empty").unwrap();
    let host = g.page("Host").unwrap();
    let blk = g.append_block(host, "link [[Explicit Empty]] and [[Auto Ephemeral]]").unwrap();
    assert!(!g.node(explicit).unwrap().auto_created);
    let auto_page = g.page_by_name("Auto Ephemeral").unwrap();
    assert!(g.node(auto_page).unwrap().auto_created);

    assert!(g.save_block(blk, "plain text"));
    assert!(g.page_by_name("Explicit Empty").is_some());
    assert!(g.page_by_name("Auto Ephemeral").is_none());

    let promoted = g.append_block(host, "link [[Promoted Page]]").unwrap();
    g.page("Promoted Page").unwrap();
    assert!(g.save_block(promoted, "no ref"));
    assert!(g.page_by_name("Promoted Page").is_some());
}

#[test]
fn query_excludes_whiteboard_shapes_and_pages() {
    let mut g = Graph::new();
    let note_page = g.page("Notes").unwrap();
    let note_blk = g.append_block(note_page, "Findable needle TODO item").unwrap();
    let wb = g.whiteboard("Architecture Board").unwrap();
    let shape_blk = g
        .add_shape(
            wb,
            ShapeKind::Text,
            ShapeRect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 },
            "Findable needle shape",
        )
        .unwrap();

    let text_hits = g.run_query("\"Findable needle\"").unwrap();
    assert!(text_hits.contains(&note_blk));
    assert!(!text_hits.contains(&shape_blk));

    let not_hits = g.run_query("(not (task done))").unwrap();
    assert!(not_hits.contains(&note_blk));
    assert!(!not_hits.contains(&shape_blk));
}
