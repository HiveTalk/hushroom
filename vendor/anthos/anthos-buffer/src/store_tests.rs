use std::path::Path;
use std::sync::Arc;

use anthos_contracts::MemoryFs;

use super::*;

#[test]
fn sequential_cobuilder_edits_compose_and_dirty_ui_buffers_are_never_clobbered() {
    let root = Path::new("/ws");
    let mem_fs = Arc::new(MemoryFs::from_files(
        root,
        &[("src/lib.rs", "pub fn calc() -> i32 {\r\n    1\r\n}\r\n")],
    ));
    let store = BufferStore::with_fs(mem_fs.clone());
    let abs = root.join("src/lib.rs");

    let r1 = store
        .apply_agent_mutation(
            &abs,
            "src/lib.rs",
            BufferMutationOp::EditExact {
                target: "    1",
                replacement: "    let base = 10;\n    base",
            },
            false,
            16 * 1024 * 1024,
        )
        .expect("edit 1");
    assert!(matches!(r1, BufferMutationResult::Staged { .. }));

    let r2 = store
        .apply_agent_mutation(
            &abs,
            "src/lib.rs",
            BufferMutationOp::EditExact {
                target: "    let base = 10;\n    base",
                replacement: "    let base = 10;\n    base + 32",
            },
            false,
            16 * 1024 * 1024,
        )
        .expect("edit 2 composes on edit 1");
    match r2 {
        BufferMutationResult::Staged {
            original,
            proposed,
            line_ending,
            protected_dirty_ui,
        } => {
            assert_eq!(original, "pub fn calc() -> i32 {\n    1\n}\n");
            assert_eq!(
                proposed,
                "pub fn calc() -> i32 {\n    let base = 10;\n    base + 32\n}\n"
            );
            assert_eq!(line_ending, LineEnding::Windows);
            assert!(!protected_dirty_ui);
        }
        other => panic!("expected Staged, got {other:?}"),
    }

    let snap = store.read_snapshot(&abs, "src/lib.rs", 1024 * 1024).unwrap();
    assert!(snap.text().contains("base + 32"));
    let (disk_raw, _) = mem_fs.read_text_lossless(&abs, 1024 * 1024).unwrap();
    assert_eq!(disk_raw, "pub fn calc() -> i32 {\r\n    1\r\n}\r\n");

    store.clear_staged();
    store.sync_ui_buffer(
        "src/lib.rs",
        "pub fn calc() -> i32 {\n    999 // unsaved user keystrokes\n}\n",
        LineEnding::Windows,
        true,
        None,
    );

    let r3 = store
        .apply_agent_mutation(
            &abs,
            "src/lib.rs",
            BufferMutationOp::EditExact {
                target: "999 // unsaved user keystrokes",
                replacement: "1000 // agent + user preserved",
            },
            true,
            16 * 1024 * 1024,
        )
        .expect("dirty UI buffer stages instead of clobbering");
    match r3 {
        BufferMutationResult::Staged {
            proposed,
            protected_dirty_ui,
            ..
        } => {
            assert!(protected_dirty_ui, "must protect dirty UI buffer");
            assert!(proposed.contains("1000 // agent + user preserved"));
        }
        other => panic!("expected Staged protection, got {other:?}"),
    }
}
