//! Read-marker synchronization document (`hushroom/read/v1`).
//!
//! Mirrors upstream Staircase `ReadMarks.kt`:
//! - Compact JSON payload encrypted with `TipDocKeys::derive(dek, "hushroom/read/v1")`
//! - Stored in `kind: 30078` app-specific replaceable event with `"d"` tag derived from DEK
//! - Wire format: `{"v":1,"m":{"<gid16>":[cursor_ms, day]}}`
//! - Retention: marks drop after `CARRY_DAYS` (30 days) of inactivity when not bumped
//! - Size cap: `MAX_BYTES` (65,535 bytes) keeps the newest marks within the relay cap

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const READ_EVENT_KIND: u16 = 30078;
pub const READ_SALT: &str = "hushroom/read/v1";
/// The salt up to 0.0.7, which is also the Staircase app's. Marks found only
/// under it are read once; nothing is written there.
pub const READ_SALT_BEFORE: &str = "staircase/read/v1";
pub const VERSION: u32 = 1;
pub const CARRY_DAYS: i64 = 30;
pub const MAX_BYTES: usize = 65_535;
pub const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMark {
    pub cursor: i64,
    pub day: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReadMarksDoc {
    pub marks: BTreeMap<String, ReadMark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadMarkRow {
    pub gid: String,
    pub last_read_cursor: i64,
    pub updated_at: i64,
}

/// Normalize a 16-hex prefix or full group id into a canonical 16-char lowercase key.
pub fn key(gid: &str) -> String {
    let trimmed = gid.trim().to_ascii_lowercase();
    let hex_only: String = trimmed
        .chars()
        .take(16)
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    if hex_only.len() == 16 {
        hex_only
    } else {
        trimmed.chars().take(16).collect()
    }
}

pub fn day_of(ts_ms: i64) -> i64 {
    ts_ms.div_euclid(DAY_MS)
}

pub fn decode(raw: &str) -> ReadMarksDoc {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return ReadMarksDoc::default();
    };
    let Some(v) = val.get("v").and_then(Value::as_u64) else {
        return ReadMarksDoc::default();
    };
    if v as u32 != VERSION {
        return ReadMarksDoc::default();
    }
    let Some(obj) = val.get("m").and_then(Value::as_object) else {
        return ReadMarksDoc::default();
    };
    let mut marks = BTreeMap::new();
    for (k, entry) in obj {
        let Some(arr) = entry.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let Some(cursor) = arr[0].as_i64() else {
            continue;
        };
        let Some(day) = arr[1].as_i64() else {
            continue;
        };
        if cursor <= 0 {
            continue;
        }
        let norm_k = key(k);
        if !norm_k.is_empty() {
            marks.insert(norm_k, ReadMark { cursor, day });
        }
    }
    ReadMarksDoc { marks }
}

pub fn encode(doc: &ReadMarksDoc) -> String {
    let mut map = serde_json::Map::new();
    for (k, m) in &doc.marks {
        map.insert(k.clone(), json!([m.cursor, m.day]));
    }
    json!({
        "v": VERSION,
        "m": Value::Object(map),
    })
    .to_string()
}

/// Element-wise max merge: each gid keeps whichever side has the higher cursor
/// (breaking ties on higher day).
pub fn merge(a: &ReadMarksDoc, b: &ReadMarksDoc) -> ReadMarksDoc {
    let mut out = a.marks.clone();
    for (k, mb) in &b.marks {
        match out.get(k) {
            Some(ma) => {
                if mb.cursor > ma.cursor || (mb.cursor == ma.cursor && mb.day > ma.day) {
                    out.insert(k.clone(), *mb);
                }
            }
            None => {
                out.insert(k.clone(), *mb);
            }
        }
    }
    ReadMarksDoc { marks: out }
}

/// Build an outgoing document merging local SQLite `rows` with the previous remote `remote`,
/// pruning marks stale past `CARRY_DAYS` relative to `now_ms`, and trimming oldest if over `MAX_BYTES`.
pub fn outgoing(rows: &[ReadMarkRow], remote: &ReadMarksDoc, now_ms: i64) -> ReadMarksDoc {
    let today = day_of(now_ms);
    let min_day = today - CARRY_DAYS;

    let mut merged = BTreeMap::new();
    for (k, m) in &remote.marks {
        if m.cursor > 0 && m.day >= min_day {
            merged.insert(k.clone(), *m);
        }
    }
    for row in rows {
        if row.last_read_cursor <= 0 {
            continue;
        }
        let k = key(&row.gid);
        if k.is_empty() {
            continue;
        }
        let row_day = if row.updated_at > 0 {
            day_of(row.updated_at)
        } else {
            today
        };
        let prev = merged.get(&k).copied();
        let next = match prev {
            Some(p) if p.cursor >= row.last_read_cursor => {
                // Keep remote cursor, bump day if local row was read more recently.
                ReadMark {
                    cursor: p.cursor,
                    day: p.day.max(row_day),
                }
            }
            _ => ReadMark {
                cursor: row.last_read_cursor,
                day: row_day.max(today.min(row_day)),
            },
        };
        if next.day >= min_day {
            merged.insert(k, next);
        }
    }

    let mut doc = ReadMarksDoc { marks: merged };
    if encode(&doc).len() > MAX_BYTES {
        // Evict oldest (day, cursor) entries until within relay cap.
        let mut by_age: Vec<(String, ReadMark)> =
            doc.marks.iter().map(|(k, m)| (k.clone(), *m)).collect();
        by_age.sort_by_key(|(k, m)| (m.day, m.cursor, k.clone()));
        for (k, _) in by_age {
            if encode(&doc).len() <= MAX_BYTES {
                break;
            }
            doc.marks.remove(&k);
        }
    }
    doc
}

/// True when every non-zero local row cursor is already represented at >= cursor in `remote`.
pub fn covers(remote: &ReadMarksDoc, rows: &[ReadMarkRow]) -> bool {
    for row in rows {
        if row.last_read_cursor <= 0 {
            continue;
        }
        let k = key(&row.gid);
        let Some(m) = remote.marks.get(&k) else {
            return false;
        };
        if m.cursor < row.last_read_cursor {
            return false;
        }
    }
    true
}

/// True when `remote` contains any gid mark strictly ahead of our local rows.
pub fn ahead(remote: &ReadMarksDoc, rows: &[ReadMarkRow]) -> bool {
    let local: BTreeMap<String, i64> = rows
        .iter()
        .map(|r| (key(&r.gid), r.last_read_cursor))
        .collect();
    for (k, m) in &remote.marks {
        let cur = local.get(k).copied().unwrap_or(0);
        if m.cursor > cur {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_merge_carry_and_cap() {
        let now_ms = 20_000 * DAY_MS;
        let rows = vec![
            ReadMarkRow {
                gid: "0123456789abcdef".into(),
                last_read_cursor: 500,
                updated_at: now_ms,
            },
            ReadMarkRow {
                gid: "fedcba9876543210".into(),
                last_read_cursor: 0,
                updated_at: now_ms,
            },
        ];
        let mut remote_marks = BTreeMap::new();
        remote_marks.insert(
            "0123456789abcdef".into(),
            ReadMark {
                cursor: 450,
                day: day_of(now_ms) - 2,
            },
        );
        remote_marks.insert(
            "aaaaaaaaaaaaaaaa".into(),
            ReadMark {
                cursor: 900,
                day: day_of(now_ms) - 5,
            },
        );
        remote_marks.insert(
            "bbbbbbbbbbbbbbbb".into(),
            ReadMark {
                cursor: 120,
                day: day_of(now_ms) - 40, // Expired past CARRY_DAYS
            },
        );
        let remote = ReadMarksDoc {
            marks: remote_marks,
        };

        assert!(!covers(&remote, &rows));
        assert!(ahead(&remote, &rows));

        let out = outgoing(&rows, &remote, now_ms);
        assert_eq!(out.marks.get("0123456789abcdef").unwrap().cursor, 500);
        assert_eq!(out.marks.get("aaaaaaaaaaaaaaaa").unwrap().cursor, 900);
        assert!(!out.marks.contains_key("bbbbbbbbbbbbbbbb"));
        assert!(!out.marks.contains_key("fedcba9876543210"));

        let wire = encode(&out);
        let decoded = decode(&wire);
        assert_eq!(decoded, out);

        let merged = merge(&remote, &out);
        assert_eq!(merged.marks.get("0123456789abcdef").unwrap().cursor, 500);
        assert!(covers(&out, &rows));
    }
}
