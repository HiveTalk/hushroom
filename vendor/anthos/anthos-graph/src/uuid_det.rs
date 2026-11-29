//! Deterministic UUIDs matching Logseq's `logseq.common.uuid` format.

use crate::model::Eid;
use crate::parse;

/// Deterministic journal page UUID: `00000001-yyyy-mmdd-0000-000000000000`.
pub fn journal_uuid(day: u32) -> u128 {
    let year = day / 10_000;
    let mmdd = day % 10_000;
    if year <= 9_999 {
        let formatted = format!("00000001-{year:04}-{mmdd:04}-0000-000000000000");
        if let Some(uuid) = parse::parse_uuid(&formatted) {
            return uuid;
        }
    }
    ((0x0000_0001u128) << 96) | (day as u128)
}

/// Deterministic UUID for built-in schema pages and properties (`00000002-...`).
pub fn builtin_page_uuid(eid: Eid) -> u128 {
    ((0x0000_0002u128) << 96) | (eid as u128)
}

/// Deterministic UUID for built-in closed property values (`00000004-...`).
pub fn builtin_value_uuid(eid: Eid) -> u128 {
    ((0x0000_0004u128) << 96) | (eid as u128)
}
