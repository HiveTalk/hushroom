use std::path::Path;
use std::time::Duration;

use super::{FsEventKind, MemoryFs, RealFs, WorkspaceFs};

#[test]
fn memory_fs_tracks_mtime_crlf_symlinks_binary_guard_and_watcher_events() {
    let root = Path::new("/ws");
    let fs = MemoryFs::from_files(
        root,
        &[
            ("src/lib.rs", "pub fn a() -> u32 {\r\n    1\r\n}\r\n"),
            ("Makefile", "all:\n\tcargo build\n"),
        ],
    );

    let mut watcher = fs.watch(root, Duration::from_millis(100));

    let (txt, m1) = fs
        .read_text_lossless(&root.join("src/lib.rs"), 1024 * 1024)
        .expect("read crlf file");
    assert!(txt.contains("\r\n"), "CRLF must survive read_text_lossless");

    let m2 = fs
        .write_atomic(&root.join("src/lib.rs"), b"pub fn a() -> u32 {\r\n    2\r\n}\r\n")
        .expect("atomic write");
    assert!(m2.is_newer_than(&m1), "FsMTime must advance strictly on write");

    // Binary file guard rejects NUL bytes cleanly.
    fs.write_atomic(&root.join("assets/logo.bin"), &[0x89, b'P', b'N', b'G', 0x00, 0x01])
        .expect("write binary");
    let bin_err = fs
        .read_text_lossless(&root.join("assets/logo.bin"), 1024 * 1024)
        .expect_err("binary file must be rejected");
    assert!(bin_err.contains("Binary file"));

    // Symlink resolution and cycle protection.
    fs.create_symlink(&root.join("src/linked_make"), Path::new("../Makefile"))
        .expect("create symlink");
    let linked_meta = fs.metadata(&root.join("src/linked_make")).expect("stat symlink");
    assert!(linked_meta.is_symlink && !linked_meta.is_dir);
    let (linked_txt, _) = fs
        .read_text_lossless(&root.join("src/linked_make"), 1024 * 1024)
        .expect("read through symlink");
    assert!(linked_txt.contains("cargo build"));

    fs.create_symlink(&root.join("loop_a"), Path::new("loop_b"))
        .unwrap();
    fs.create_symlink(&root.join("loop_b"), Path::new("loop_a"))
        .unwrap();
    assert!(
        fs.metadata(&root.join("loop_a"))
            .expect_err("cycle must fail")
            .contains("cycle")
    );

    // Watcher events fire deterministically without sleeping.
    let events = watcher.drain_events();
    assert!(
        events
            .iter()
            .any(|e| e.path == Path::new("/ws/src/lib.rs") && e.kind == FsEventKind::Modified)
    );
    assert!(
        events
            .iter()
            .any(|e| e.path == Path::new("/ws/assets/logo.bin") && e.kind == FsEventKind::Created)
    );
}

#[test]
fn real_fs_atomic_write_preserves_contents_and_advances_mtime() {
    let dir = std::env::temp_dir().join(format!("anthos_realfs_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let fs = RealFs;
    let file = dir.join("nested/hello.py");

    let m1 = fs
        .write_atomic(&file, b"print('v1')\r\n")
        .expect("atomic write 1");
    let (txt1, _) = fs.read_text_lossless(&file, 1024 * 1024).expect("read 1");
    assert_eq!(txt1, "print('v1')\r\n");

    let m2 = fs
        .write_atomic(&file, b"print('v2')\r\n")
        .expect("atomic write 2");
    assert!(
        m2.is_newer_than(&m1),
        "RealFs generation stamp must keep rapid writes ordered"
    );

    let entries = fs.read_dir(&dir.join("nested")).expect("read_dir");
    assert_eq!(entries.len(), 1, "temp sibling file must not remain after rename");
    assert_eq!(entries[0].name, "hello.py");

    let _ = fs.remove_dir_all(&dir);
}
