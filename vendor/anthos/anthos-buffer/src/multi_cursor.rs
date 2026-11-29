//! Bias-Aware Multi-Cursor & Multi-Selection Engine (`anthos_buffer::multi_cursor`).
//!
//! Modeled on Zed's `SelectionsCollection`: maintains sorted, non-overlapping [`AnchorSelection`]s
//! over [`CodeBuffer`] so `Ctrl+D` (`select_next_occurrence`), `Alt+Click` (`toggle_cursor_at_offset`),
//! column carets (`add_column_cursors`), and multi-caret typing/deletion coalesce into a **single**
//! `CodeBuffer` transaction (atomic `Ctrl+Z` undo across all `N` carets).

use std::ops::Range;

use crate::code_buffer::{
    Anchor, BufferSnapshot, CodeBuffer, OffsetRangeExt, Point, ToOffset,
};

/// Single selection or zero-width caret anchored inside a [`CodeBuffer`].
#[derive(Clone, Copy, Debug)]
pub struct AnchorSelection {
    pub start: Anchor,
    pub end: Anchor,
    pub reversed: bool,
}

impl AnchorSelection {
    pub fn resolved_range(&self, snap: &BufferSnapshot) -> Range<usize> {
        let r = (self.start..self.end).to_offset(snap);
        r.start.min(r.end)..r.start.max(r.end)
    }

    pub fn cursor_offset(&self, snap: &BufferSnapshot) -> usize {
        let r = self.resolved_range(snap);
        if self.reversed { r.start } else { r.end }
    }
}

/// Sorted, non-overlapping collection of [`AnchorSelection`]s with newest-selection tracking.
#[derive(Clone, Debug, Default)]
pub struct SelectionsCollection {
    selections: Vec<AnchorSelection>,
    newest_idx: usize,
}

impl SelectionsCollection {
    pub fn new() -> Self { Self::default() }
    pub fn single_at(buf: &CodeBuffer, offset: usize) -> Self { Self::single_range(buf, offset..offset, false) }
    pub fn single_range(buf: &CodeBuffer, range: Range<usize>, reversed: bool) -> Self {
        let mut col = Self::new();
        col.set_single(buf, range, reversed);
        col
    }
    pub fn set_single(&mut self, buf: &CodeBuffer, range: Range<usize>, reversed: bool) {
        let len = buf.len();
        let s = range.start.min(len);
        let e = range.end.min(len).max(s);
        self.selections.clear();
        self.selections.push(make_anchor_sel(buf, s..e, reversed));
        self.newest_idx = 0;
    }
    pub fn count(&self) -> usize { self.selections.len() }
    pub fn is_empty(&self) -> bool { self.selections.is_empty() }
    pub fn selections(&self) -> &[AnchorSelection] { &self.selections }
    pub fn resolved_ranges(&self, snap: &BufferSnapshot) -> Vec<Range<usize>> {
        self.selections.iter().map(|s| s.resolved_range(snap)).collect()
    }
    pub fn cursor_offsets(&self, snap: &BufferSnapshot) -> Vec<usize> {
        self.selections.iter().map(|s| s.cursor_offset(snap)).collect()
    }

    /// `Alt+Click`: toggles a caret at `offset` (keeps at least 1 caret).
    pub fn toggle_cursor_at_offset(&mut self, buf: &CodeBuffer, offset: usize) {
        let snap = buf.snapshot();
        let clamped = offset.min(snap.len());
        let mut ranges: Vec<(Range<usize>, bool)> = self
            .selections
            .iter()
            .map(|s| (s.resolved_range(&snap), s.reversed))
            .collect();
        if ranges.len() > 1
            && let Some(hit) = ranges
                .iter()
                .position(|(r, _)| (r.is_empty() && r.start == clamped) || (clamped >= r.start && clamped < r.end))
        {
            ranges.remove(hit);
            self.rebuild_from_ranges(buf, ranges, clamped..clamped);
            return;
        }
        ranges.push((clamped..clamped, false));
        self.rebuild_from_ranges(buf, ranges, clamped..clamped);
    }

    /// Adds vertical column carets from `start_row` through `end_row` (inclusive) at byte column `target_col`.
    pub fn add_column_cursors(
        &mut self,
        buf: &CodeBuffer,
        start_row: u32,
        end_row: u32,
        target_col: u32,
    ) {
        let snap = buf.snapshot();
        let total_rows = snap.row_count();
        if total_rows == 0 {
            return;
        }
        let lo = start_row.min(end_row).min(total_rows - 1);
        let hi = start_row.max(end_row).min(total_rows - 1);
        let text = snap.text();
        let lines: Vec<&str> = text.split('\n').collect();

        let mut ranges: Vec<(Range<usize>, bool)> = self
            .selections
            .iter()
            .map(|s| (s.resolved_range(&snap), s.reversed))
            .collect();
        let mut last_off = 0usize;
        for row in lo..=hi {
            let line_len = lines.get(row as usize).map_or(0, |l| l.len());
            let mut col = (target_col as usize).min(line_len);
            if let Some(line) = lines.get(row as usize) {
                while col > 0 && !line.is_char_boundary(col) {
                    col -= 1;
                }
            }
            let off = Point::new(row, col as u32).to_offset(&snap);
            ranges.push((off..off, false));
            last_off = off;
        }
        self.rebuild_from_ranges(buf, ranges, last_off..last_off);
    }

    /// `Ctrl+D`: expands an empty caret to its enclosing word, or adds the next exact match in `buf`.
    pub fn select_next_occurrence(&mut self, buf: &CodeBuffer) -> bool {
        let snap = buf.snapshot();
        let text = snap.text();
        if text.is_empty() {
            return false;
        }
        if self.selections.is_empty() {
            self.set_single(buf, 0..0, false);
        }
        let idx = self.newest_idx.min(self.selections.len() - 1);
        let newest_range = self.selections[idx].resolved_range(&snap);

        if newest_range.is_empty() {
            let Some(word_range) = word_range_at(&text, newest_range.start) else {
                return false;
            };
            let mut ranges: Vec<(Range<usize>, bool)> = self
                .selections
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    if i == idx {
                        (word_range.clone(), false)
                    } else {
                        (s.resolved_range(&snap), s.reversed)
                    }
                })
                .collect();
            ranges.sort_by_key(|(r, _)| r.start);
            self.rebuild_from_ranges(buf, ranges, word_range);
            return true;
        }

        let needle = &text[newest_range.clone()];
        let existing: Vec<Range<usize>> = self.resolved_ranges(&snap);
        let next_match = find_next_unselected(&text, needle, newest_range.end, &existing)
            .or_else(|| find_next_unselected(&text, needle, 0, &existing));

        let Some(found) = next_match else {
            return false;
        };
        let mut ranges: Vec<(Range<usize>, bool)> = self
            .selections
            .iter()
            .map(|s| (s.resolved_range(&snap), s.reversed))
            .collect();
        ranges.push((found.clone(), false));
        self.rebuild_from_ranges(buf, ranges, found);
        true
    }

    /// Inserts `inserted` at every selection in a **single** atomic undo transaction.
    pub fn apply_insert_all(&mut self, buf: &mut CodeBuffer, inserted: &str) -> Vec<usize> {
        if self.selections.is_empty() {
            return Vec::new();
        }
        let snap = buf.snapshot();
        let resolved = coalesce_ranges(self.resolved_ranges(&snap));
        let edits: Vec<(Range<usize>, String)> = resolved
            .iter()
            .map(|r| (r.clone(), inserted.to_string()))
            .collect();
        buf.edit_transactional(edits);

        let mut new_carets = Vec::with_capacity(resolved.len());
        let mut delta: isize = 0;
        let ins_len = inserted.len() as isize;
        for r in resolved {
            let old_len = (r.end - r.start) as isize;
            let new_end = ((r.start as isize) + delta + ins_len).max(0) as usize;
            new_carets.push(new_end);
            delta += ins_len - old_len;
        }
        let caret_ranges = new_carets.iter().map(|&c| (c..c, false)).collect();
        let last = new_carets.last().copied().unwrap_or(0);
        self.rebuild_from_ranges(buf, caret_ranges, last..last);
        new_carets
    }

    /// Applies `Backspace` across all carets/selections in a **single** atomic undo transaction.
    pub fn apply_backspace_all(&mut self, buf: &mut CodeBuffer) -> Vec<usize> {
        self.apply_char_delete(buf, false)
    }

    /// Applies forward `Delete` across all carets/selections in a **single** atomic undo transaction.
    pub fn apply_delete_all(&mut self, buf: &mut CodeBuffer) -> Vec<usize> {
        self.apply_char_delete(buf, true)
    }

    fn apply_char_delete(&mut self, buf: &mut CodeBuffer, forward: bool) -> Vec<usize> {
        let snap = buf.snapshot();
        let text = snap.text();
        let del_ranges: Vec<Range<usize>> = self
            .selections
            .iter()
            .map(|sel| {
                let r = sel.resolved_range(&snap);
                if !r.is_empty() {
                    r
                } else if forward && r.start < text.len() {
                    r.start..next_char_boundary(&text, r.start)
                } else if !forward && r.start > 0 {
                    prev_char_boundary(&text, r.start)..r.start
                } else {
                    r.start..r.start
                }
            })
            .collect();
        self.apply_delete_ranges_atomic(buf, del_ranges)
    }

    fn apply_delete_ranges_atomic(
        &mut self,
        buf: &mut CodeBuffer,
        raw_ranges: Vec<Range<usize>>,
    ) -> Vec<usize> {
        let merged = coalesce_ranges(raw_ranges);
        let non_empty: Vec<(Range<usize>, String)> = merged
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r.clone(), String::new()))
            .collect();
        if !non_empty.is_empty() {
            buf.edit_transactional(non_empty);
        }
        let mut new_carets = Vec::with_capacity(merged.len());
        let mut removed_so_far = 0usize;
        for r in merged {
            let new_pos = r.start.saturating_sub(removed_so_far);
            new_carets.push(new_pos);
            removed_so_far += r.end - r.start;
        }
        let caret_ranges = new_carets.iter().map(|&c| (c..c, false)).collect();
        let last = new_carets.last().copied().unwrap_or(0);
        self.rebuild_from_ranges(buf, caret_ranges, last..last);
        new_carets
    }

    fn rebuild_from_ranges(
        &mut self,
        buf: &CodeBuffer,
        mut ranges: Vec<(Range<usize>, bool)>,
        newest_target: Range<usize>,
    ) {
        ranges.sort_by_key(|(r, _)| (r.start, r.end));
        let mut merged: Vec<(Range<usize>, bool)> = Vec::with_capacity(ranges.len());
        for (r, rev) in ranges {
            if let Some((last, _)) = merged.last_mut() {
                if r.start < last.end
                    || (r.is_empty() && last.start == last.end && r.start == last.start)
                {
                    last.end = last.end.max(r.end);
                    continue;
                }
            }
            merged.push((r, rev));
        }
        self.newest_idx = merged
            .iter()
            .position(|(r, _)| r.start <= newest_target.start && r.end >= newest_target.end)
            .unwrap_or(merged.len().saturating_sub(1));
        self.selections = merged
            .into_iter()
            .map(|(r, rev)| make_anchor_sel(buf, r, rev))
            .collect();
    }
}

fn make_anchor_sel(buf: &CodeBuffer, range: Range<usize>, reversed: bool) -> AnchorSelection {
    if range.is_empty() {
        let a = buf.anchor_before(range.start);
        AnchorSelection { start: a, end: a, reversed: false }
    } else {
        AnchorSelection {
            start: buf.anchor_before(range.start),
            end: buf.anchor_after(range.end),
            reversed,
        }
    }
}

fn coalesce_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = out.last_mut() {
            if r.start < last.end || (r.is_empty() && last.start == last.end && r.start == last.start) {
                last.end = last.end.max(r.end);
                continue;
            }
        }
        out.push(r);
    }
    out
}

fn word_range_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let is_w = |c: char| c.is_alphanumeric() || c == '_';
    let clamped = offset.min(text.len());
    let (mut start, mut end) = (clamped, clamped);
    while start > 0 {
        let prev = prev_char_boundary(text, start);
        if text[prev..start].chars().next().is_some_and(is_w) { start = prev; } else { break; }
    }
    while end < text.len() {
        let next = next_char_boundary(text, end);
        if text[end..next].chars().next().is_some_and(is_w) { end = next; } else { break; }
    }
    (end > start).then_some(start..end)
}

fn find_next_unselected(text: &str, needle: &str, from: usize, existing: &[Range<usize>]) -> Option<Range<usize>> {
    let mut at = from.min(text.len());
    while at <= text.len() {
        let start = at + text[at..].find(needle)?;
        let end = start + needle.len();
        if !existing.iter().any(|e| start < e.end && end > e.start) {
            return Some(start..end);
        }
        at = next_char_boundary(text, start);
    }
    None
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.saturating_sub(1).min(s.len());
    while i > 0 && !s.is_char_boundary(i) { i -= 1; }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = (idx + 1).min(s.len());
    while i < s.len() && !s.is_char_boundary(i) { i += 1; }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_d_multi_select_edits_all_occurrences_and_undoes_in_one_step() {
        let mut buf = CodeBuffer::new("let foo = 1;\nlet bar = foo + foo;\n");
        let mut sels = SelectionsCollection::single_at(&buf, 5);

        assert!(sels.select_next_occurrence(&buf));
        assert_eq!(sels.count(), 1);
        assert!(sels.select_next_occurrence(&buf));
        assert!(sels.select_next_occurrence(&buf));
        assert_eq!(sels.count(), 3);

        sels.apply_insert_all(&mut buf, "count");
        assert_eq!(buf.text(), "let count = 1;\nlet bar = count + count;\n");

        assert!(buf.undo());
        assert_eq!(buf.text(), "let foo = 1;\nlet bar = foo + foo;\n");
    }

    #[test]
    fn column_cursors_and_atomic_backspace_work_cleanly() {
        let mut buf = CodeBuffer::new("  alpha\n  beta\n  gamma");
        let mut sels = SelectionsCollection::new();
        sels.add_column_cursors(&buf, 0, 2, 2);
        assert_eq!(sels.count(), 3);
        sels.apply_backspace_all(&mut buf);
        assert_eq!(buf.text(), " alpha\n beta\n gamma");
        assert!(buf.undo());
        assert_eq!(buf.text(), "  alpha\n  beta\n  gamma");
    }
}
