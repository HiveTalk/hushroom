use std::fs::{self, OpenOptions};
use std::io::Write as _;

use serde_json::{json, Value};

use super::*;

struct Counter;
impl Projection for Counter {
    type State = i64;
    fn accepts(e: &LedgerEvent) -> bool {
        e.stream == "counter:a"
    }
    fn apply(s: &mut i64, e: &LedgerEvent) {
        *s += e.payload.get("by").and_then(Value::as_i64).unwrap_or(0);
    }
}

#[test]
fn appends_versions_streams_and_detects_conflicts() {
    let mut l = Ledger::in_memory();
    l.append(EventDraft::new("counter:a", "inc", "user", json!({"by": 2}))).unwrap();
    l.append(EventDraft::new("counter:b", "inc", "agent:@x", json!({"by": 9})).turn("t1")).unwrap();
    let e3 = l.append_expecting(EventDraft::new("counter:a", "inc", "user", json!({"by": 3})), 1).unwrap();
    assert_eq!((e3.seq, e3.version), (3, 2));
    let err = l.append_expecting(EventDraft::new("counter:a", "inc", "user", json!({})), 1).unwrap_err();
    assert!(matches!(err, LedgerError::Conflict { actual: 2, .. }));
    assert_eq!(Counter::replay(l.stream("counter:a")), 5);
    assert_eq!(Counter::replay(l.stream_until("counter:a", 1)), 2);
    assert_eq!(l.since(2).len(), 1);
    assert_eq!(l.streams_with_prefix("counter:"), vec!["counter:a", "counter:b"]);
}

#[test]
fn cursor_catches_up_incrementally() {
    let mut l = Ledger::in_memory();
    let mut cur = ProjectionCursor::<Counter>::new();
    l.append(EventDraft::new("counter:a", "inc", "user", json!({"by": 1}))).unwrap();
    assert_eq!(cur.catch_up(&l), 1);
    l.append(EventDraft::new("counter:b", "inc", "user", json!({"by": 1}))).unwrap();
    l.append(EventDraft::new("counter:a", "inc", "user", json!({"by": 4}))).unwrap();
    assert_eq!(cur.catch_up(&l), 1);
    assert_eq!((cur.state, cur.last_seq), (5, 3));
}

#[test]
fn persists_reloads_tolerates_torn_tail_and_snapshots() {
    let dir = std::env::temp_dir().join(format!("anthos-ledger-test-{}", now_ms()));
    {
        let mut l = Ledger::open(&dir).unwrap();
        l.append(EventDraft::new("counter:a", "inc", "user", json!({"by": 7})).layer("user")).unwrap();
        l.save_snapshot("counter:a", 1, &json!(7)).unwrap();
    }
    // Simulate a crash mid-write.
    let mut f = OpenOptions::new().append(true).open(dir.join(LEDGER_FILE)).unwrap();
    write!(f, "{{\"seq\":2,\"stream\":\"coun").unwrap();
    drop(f);
    let mut l = Ledger::open(&dir).unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(l.stream_version("counter:a"), 1);
    assert_eq!(l.load_snapshot("counter:a"), Some((1, json!(7))));
    assert!(SnapshotStrategy::Light { every: 1 }.should_snapshot(1));
    assert!(!SnapshotStrategy::Full.should_snapshot(1));
    let e = l.append(EventDraft::new("counter:a", "inc", "user", json!({"by": 1}))).unwrap();
    assert_eq!(e.seq, 2);
    // The append after a torn tail must survive a reload.
    let reloaded = Ledger::open(&dir).unwrap();
    assert_eq!(reloaded.len(), 2);
    assert_eq!(Counter::replay(reloaded.stream("counter:a")), 8);
    let _ = fs::remove_dir_all(&dir);
}
