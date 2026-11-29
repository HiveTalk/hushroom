//! GPU-free bias-anchored [`SnippetSession`] (`anthos_buffer::snippet`).
//!
//! Stores each snippet tabstop as a pair of CRDT [`Anchor`]s (`Bias::Left` start, `Bias::Right`
//! end) over [`CodeBuffer`] so interactive edits inside `$1` expand cleanly inside the active
//! placeholder while automatically shifting `$2..$0` tabstops without offset drift.

use std::collections::HashSet;
use std::ops::Range;

use crate::code_buffer::{Anchor, BufferSnapshot, CodeBuffer, ToOffset};

/// A single tabstop span tracked inside a [`SnippetSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetTabstop {
    pub index: u32,
    pub start: Anchor,
    pub end: Anchor,
}

/// Interactive tabstop state machine anchored to [`CodeBuffer`] snapshots.
#[derive(Clone, Debug)]
pub struct SnippetSession {
    stops: Vec<SnippetTabstop>,
    cursor_idx: usize,
}

impl SnippetSession {
    /// Expands `template` (`$1`, `${1:placeholder}`, `$0`, with `\$`/`\}`/`\\` escapes), applies
    /// the insertion transactionally into `buf`, anchors every tabstop, and returns `(self,
    /// first_stop_range)`.
    pub fn insert(
        buf: &mut CodeBuffer,
        replace_range: Range<usize>,
        template: &str,
    ) -> (Self, Range<usize>) {
        let len = buf.len();
        let s = replace_range.start.min(len);
        let e = replace_range.end.min(len).max(s);
        let (expanded, raw_stops) = parse_and_expand_snippet(template);

        buf.edit_transactional([(s..e, expanded)]);
        let snap = buf.snapshot();
        let stops: Vec<SnippetTabstop> = raw_stops
            .into_iter()
            .map(|(index, rs, re)| {
                let abs_s = (s + rs).min(snap.len());
                let abs_e = (s + re).min(snap.len()).max(abs_s);
                SnippetTabstop {
                    index,
                    start: snap.anchor_before(abs_s),
                    end: snap.anchor_after(abs_e),
                }
            })
            .collect();

        let session = Self {
            stops,
            cursor_idx: 0,
        };
        let first = session.current_range(&snap).unwrap_or(s..s);
        (session, first)
    }

    pub fn stop_count(&self) -> usize {
        self.stops.len()
    }

    pub fn active_index(&self) -> Option<u32> {
        self.stops.get(self.cursor_idx).map(|s| s.index)
    }

    pub fn is_at_final_stop(&self) -> bool {
        self.stops.get(self.cursor_idx).is_some_and(|s| s.index == 0)
    }

    /// Resolves the current tabstop [`Anchor`] pair into a live byte range in `snap`.
    pub fn current_range(&self, snap: &BufferSnapshot) -> Option<Range<usize>> {
        let stop = self.stops.get(self.cursor_idx)?;
        let s = stop.start.to_offset(snap).min(snap.len());
        let e = stop.end.to_offset(snap).min(snap.len()).max(s);
        Some(s..e)
    }

    /// Advances to the next tabstop and returns its live byte range (`None` when exhausted).
    pub fn next_tabstop(&mut self, snap: &BufferSnapshot) -> Option<Range<usize>> {
        if self.cursor_idx + 1 >= self.stops.len() {
            return None;
        }
        self.cursor_idx += 1;
        self.current_range(snap)
    }

    /// Moves backward to the previous tabstop and returns its live byte range.
    pub fn prev_tabstop(&mut self, snap: &BufferSnapshot) -> Option<Range<usize>> {
        if self.cursor_idx == 0 {
            return None;
        }
        self.cursor_idx -= 1;
        self.current_range(snap)
    }
}

fn parse_and_expand_snippet(template: &str) -> (String, Vec<(u32, usize, usize)>) {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut stops: Vec<(u32, usize, usize)> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'}' | b'\\') {
                out.push(next as char);
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some((idx, placeholder, end_i)) = parse_braced_placeholder(template, i + 2) {
                    let rs = out.len();
                    out.push_str(&placeholder);
                    let re = out.len();
                    if seen.insert(idx) {
                        stops.push((idx, rs, re));
                    }
                    i = end_i;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if let Ok(idx) = template[i + 1..j].parse::<u32>() {
                    let pos = out.len();
                    if seen.insert(idx) {
                        stops.push((idx, pos, pos));
                    }
                    i = j;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    if !seen.contains(&0) {
        let end = out.len();
        stops.push((0, end, end));
    }
    stops.sort_by_key(|(idx, _, _)| (u8::from(*idx == 0), *idx));
    (out, stops)
}

fn parse_braced_placeholder(template: &str, start: usize) -> Option<(u32, String, usize)> {
    let bytes = template.as_bytes();
    let mut j = start;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    let idx: u32 = template[start..j].parse().ok()?;
    if j < bytes.len() && bytes[j] == b'}' {
        return Some((idx, String::new(), j + 1));
    }
    if j >= bytes.len() || bytes[j] != b':' {
        return None;
    }
    j += 1;
    let mut placeholder = String::new();
    while j < bytes.len() {
        if bytes[j] == b'\\' && j + 1 < bytes.len() && matches!(bytes[j + 1], b'$' | b'}' | b'\\') {
            placeholder.push(bytes[j + 1] as char);
            j += 2;
            continue;
        }
        if bytes[j] == b'}' {
            return Some((idx, placeholder, j + 1));
        }
        let ch = template[j..].chars().next()?;
        placeholder.push(ch);
        j += ch.len_utf8();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_stop_snippet_tracks_bias_anchored_edits_without_drift() {
        let mut buf = CodeBuffer::new("// start\n\n// end\n");
        let insert_at = buf.snapshot().text().find("\n\n").expect("gap") + 1;
        let tmpl = "fn ${1:name}(${2:arg}: ${3:i32}) -> ${4:bool} {\n    $0\n}";

        let (mut sess, first_range) = SnippetSession::insert(&mut buf, insert_at..insert_at, tmpl);
        assert_eq!(sess.active_index(), Some(1));
        assert_eq!(
            buf.snapshot().text_for_range(first_range.clone()).collect::<String>(),
            "name"
        );

        // Replace `$1` (`"name"`) with a longer identifier (`"compute_metric"`, +10 bytes).
        buf.edit_interactive([(first_range, "compute_metric")]);

        let r2 = sess.next_tabstop(&buf.snapshot()).expect("$2");
        assert_eq!(sess.active_index(), Some(2));
        assert_eq!(buf.snapshot().text_for_range(r2.clone()).collect::<String>(), "arg");
        buf.edit_interactive([(r2, "sample_count")]);

        let r3 = sess.next_tabstop(&buf.snapshot()).expect("$3");
        assert_eq!(sess.active_index(), Some(3));
        assert_eq!(buf.snapshot().text_for_range(r3).collect::<String>(), "i32");

        let r4 = sess.next_tabstop(&buf.snapshot()).expect("$4");
        assert_eq!(sess.active_index(), Some(4));
        assert_eq!(buf.snapshot().text_for_range(r4).collect::<String>(), "bool");

        let r0 = sess.next_tabstop(&buf.snapshot()).expect("$0");
        assert!(sess.is_at_final_stop());
        assert!(r0.is_empty());
        assert_eq!(
            sess.prev_tabstop(&buf.snapshot()).map(|r| buf.snapshot().text_for_range(r).collect::<String>()),
            Some("bool".into())
        );

        // Ensure downstream text and rewritten signature stayed intact.
        let final_txt = buf.snapshot().text();
        assert!(final_txt.contains("fn compute_metric(sample_count: i32) -> bool"));
        assert!(final_txt.ends_with("\n// end\n"));
    }

    #[test]
    fn handles_escaped_dollars_and_implicit_final_stop() {
        let mut buf = CodeBuffer::new("");
        let (mut sess, r1) = SnippetSession::insert(&mut buf, 0..0, "let price = \"\\$100\"; // ${1:note}");
        assert_eq!(buf.snapshot().text(), "let price = \"$100\"; // note");
        assert_eq!(buf.snapshot().text_for_range(r1).collect::<String>(), "note");
        let r0 = sess.next_tabstop(&buf.snapshot()).expect("implicit $0");
        assert!(sess.is_at_final_stop());
        assert_eq!(r0, buf.len()..buf.len());
        assert!(sess.next_tabstop(&buf.snapshot()).is_none());
    }
}
