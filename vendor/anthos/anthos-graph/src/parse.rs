//! Block content parsing: `[[page]]`, `#tag`, `#[[multi word tag]]`, `((block-uuid))`,
//! leading task markers (`TODO`, `DOING`, ...) and `[#A]` priorities.

use std::ops::Range;
#[cfg(not(target_family = "wasm"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_family = "wasm")]
use web_time::{SystemTime, UNIX_EPOCH};

use crate::model::{Priority, TaskStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Page(String),
    Tag(String),
    Block(u128),
}

/// Reference tokens with their byte spans, extracted by the mldoc-compatible inline lexer.
/// Inline and fenced code spans are excluded; nested `[[a [[b]]]]` refs are included.
pub fn tokens(text: &str) -> Vec<(Range<usize>, Token)> {
    crate::inline::extract_tokens(text)
}

pub struct ParsedBlock {
    pub title: String,
    pub status: Option<TaskStatus>,
    pub priority: Option<Priority>,
}

/// Strips a leading task marker and the first `[#A]`-style priority from `text`.
pub fn parse_block(text: &str) -> ParsedBlock {
    let mut body = text.trim();
    let mut status = None;
    let (word, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    if let Some(s) = TaskStatus::from_marker(word) {
        status = Some(s);
        body = rest.trim_start();
    }
    let mut title = body.to_string();
    let mut priority = None;
    for (tag, p) in [("[#A]", Priority::High), ("[#B]", Priority::Medium), ("[#C]", Priority::Low)] {
        if let Some(at) = title.find(tag) {
            let end = (at + tag.len() + usize::from(title[at + tag.len()..].starts_with(' '))).min(title.len());
            title.replace_range(at..end, "");
            priority = Some(p);
            break;
        }
    }
    ParsedBlock { title: title.trim().to_string(), status, priority }
}

pub fn format_uuid(u: u128) -> String {
    let h = format!("{u:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

pub fn parse_uuid(s: &str) -> Option<u128> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok()).flatten()
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Logseq's default journal title format, e.g. `20261105` → `Nov 5th, 2026`.
pub fn journal_title(day: u32) -> String {
    let (y, m, d) = (day / 10_000, (day / 100) % 100, day % 100);
    let suffix = match (d % 10, d % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    let month = MONTHS.get(m.saturating_sub(1) as usize).unwrap_or(&"???");
    format!("{month} {d}{suffix}, {y}")
}

/// Converts UTC epoch days since 1970-01-01 to `yyyymmdd` (Hinnant's civil-from-days).
pub(crate) fn days_to_ymd(days: i64) -> u32 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y.max(0) * 10_000 + m * 100 + d) as u32
}

/// Converts `yyyymmdd` to UTC epoch days since 1970-01-01 (Hinnant's days-from-civil).
pub(crate) fn ymd_to_days(day: u32) -> i64 {
    let y0 = (day / 10_000) as i64;
    let m = ((day / 100) % 100).clamp(1, 12) as i64;
    let d = (day % 100).clamp(1, 31) as i64;
    let y = y0 - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Shifts a `yyyymmdd` calendar date by `delta_days` days.
pub fn shift_journal_day(day: u32, delta_days: i32) -> u32 {
    days_to_ymd(ymd_to_days(day) + i64::from(delta_days))
}

/// Midnight UTC epoch milliseconds for `yyyymmdd`.
pub fn ymd_to_epoch_ms(day: u32) -> i64 {
    ymd_to_days(day) * 86_400_000
}

/// Today's date as `yyyymmdd`, shifted by `utc_offset_minutes` (UTC when 0).
pub fn today_journal_day(utc_offset_minutes: i32) -> u32 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    days_to_ymd((secs + i64::from(utc_offset_minutes) * 60).div_euclid(86_400))
}

/// Today's local calendar date as `yyyymmdd` using the operating system's local timezone.
pub fn today_local_journal_day() -> u32 {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin::default();
        // SAFETY: `st` is a valid aligned `SYSTEMTIME` struct on the stack.
        unsafe { GetLocalTime(&mut st) };
        u32::from(st.year) * 10_000 + u32::from(st.month) * 100 + u32::from(st.day)
    }
    #[cfg(not(windows))]
    {
        today_journal_day(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_markers_and_rename() {
        let u = 0x0123_4567_89ab_4def_8123_4567_89ab_cdefu128;
        let text = format!("read [[Rust Book]] — ünïcode #learning #[[deep work]] (({})) `[[not a ref]]` # heading", format_uuid(u));
        let toks: Vec<Token> = tokens(&text).into_iter().map(|(_, t)| t).collect();
        assert_eq!(
            toks,
            vec![
                Token::Page("Rust Book".into()),
                Token::Tag("learning".into()),
                Token::Tag("deep work".into()),
                Token::Block(u),
            ]
        );

        let p = parse_block("DOING [#A] ship it");
        assert_eq!((p.status, p.priority, p.title.as_str()), (Some(TaskStatus::Doing), Some(Priority::High), "ship it"));
        assert_eq!(parse_block("TODOs are fine").status, None);

        assert_eq!(journal_title(20261105), "Nov 5th, 2026");
        assert_eq!(journal_title(20260112), "Jan 12th, 2026");
    }
}
