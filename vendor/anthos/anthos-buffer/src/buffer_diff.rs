//! Live 3-Way Git Gutter [`BufferDiff`] (`HEAD` vs Index vs Working [`BufferSnapshot`]).
//!
//! Modeled on Zed's `buffer_diff` crate: computes exact line-level diff hunks between Git `HEAD`,
//! the Git staging index, and an in-memory [`BufferSnapshot`], producing row-level [`GutterDiffKind`]
//! badges and atomic single-hunk revert (`revert_hunk_in_buffer`).

use std::collections::BTreeMap;
use std::ops::Range;

use crate::code_buffer::{Anchor, BufferSnapshot, CodeBuffer, Point, ToOffset};

/// Semantic gutter diff status for a 0-based buffer row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GutterDiffKind {
    Added,
    Modified,
    DeletedAbove,
    StagedAdded,
    StagedModified,
}

/// A contiguous changed hunk between `HEAD` (or base) and the live [`BufferSnapshot`].
#[derive(Clone, Debug)]
pub struct BufferDiffHunk {
    pub hunk_index: usize,
    pub base_row_range: Range<u32>,
    pub buffer_row_range: Range<u32>,
    pub anchor_range: Range<Anchor>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    pub kind: GutterDiffKind,
    pub staged_matches_buffer: bool,
}

/// Immutable 3-way diff projection (`HEAD` <-> Index <-> `BufferSnapshot`).
#[derive(Clone, Debug, Default)]
pub struct BufferDiff {
    hunks: Vec<BufferDiffHunk>,
    row_status: BTreeMap<u32, GutterDiffKind>,
}

impl BufferDiff {
    /// Computes live gutter status & revertable hunks from `head_text` (`HEAD:<path>`),
    /// `index_text` (`:<path>`), and `snap` (working [`BufferSnapshot`]).
    pub fn compute(
        head_text: Option<&str>,
        index_text: Option<&str>,
        snap: &BufferSnapshot,
    ) -> Self {
        let buf_str = snap.text();
        let buf_lines = split_logical_lines(&buf_str);

        let norm_head = head_text.map(normalize_lf);
        let norm_index = index_text.map(normalize_lf);

        let Some(base_str) = norm_head.as_deref().or(norm_index.as_deref()) else {
            if buf_str.is_empty() {
                return Self::default();
            }
            let mut row_status = BTreeMap::new();
            for r in 0..(buf_lines.len() as u32) {
                row_status.insert(r, GutterDiffKind::Added);
            }
            let anchor_range = snap.anchor_before(0)..snap.anchor_after(snap.len());
            let hunk = BufferDiffHunk {
                hunk_index: 0,
                base_row_range: 0..0,
                buffer_row_range: 0..(buf_lines.len() as u32),
                anchor_range,
                old_lines: Vec::new(),
                new_lines: buf_lines.iter().map(|s| (*s).to_string()).collect(),
                kind: GutterDiffKind::Added,
                staged_matches_buffer: false,
            };
            return Self {
                hunks: vec![hunk],
                row_status,
            };
        };

        let base_lines = split_logical_lines(base_str);
        let index_staged_all = norm_head.is_some()
            && norm_index
                .as_deref()
                .is_some_and(|idx| idx == buf_str && idx != base_str);
        let index_lines: Option<Vec<&str>> = norm_index.as_deref().map(split_logical_lines);

        let raw_hunks = diff_line_slices(&base_lines, &buf_lines);
        let mut hunks = Vec::with_capacity(raw_hunks.len());
        let mut row_status = BTreeMap::new();
        let max_buf_row = snap.row_count().saturating_sub(1);

        for (hunk_index, (old_r, new_r)) in raw_hunks.into_iter().enumerate() {
            let old_slice: Vec<String> = base_lines[old_r.clone()]
                .iter()
                .map(|s| (*s).to_string())
                .collect();
            let new_slice: Vec<String> = buf_lines[new_r.clone()]
                .iter()
                .map(|s| (*s).to_string())
                .collect();

            let staged_matches = index_staged_all
                || index_lines.as_ref().is_some_and(|il| {
                    norm_head.is_some()
                        && slice_appears_near(il, &new_slice, new_r.start)
                        && !slice_appears_near(&base_lines, &new_slice, old_r.start)
                });

            let kind = if old_r.is_empty() {
                if staged_matches {
                    GutterDiffKind::StagedAdded
                } else {
                    GutterDiffKind::Added
                }
            } else if new_r.is_empty() {
                GutterDiffKind::DeletedAbove
            } else if staged_matches {
                GutterDiffKind::StagedModified
            } else {
                GutterDiffKind::Modified
            };

            let buf_start = new_r.start as u32;
            let buf_end = new_r.end as u32;
            if new_r.is_empty() {
                let marker_row = buf_start.min(max_buf_row);
                row_status.entry(marker_row).or_insert(GutterDiffKind::DeletedAbove);
            } else {
                for r in buf_start..buf_end {
                    row_status.insert(r, kind);
                }
            }

            let start_off = row_start_offset(snap, buf_start);
            let end_off = if buf_end > buf_start {
                row_end_offset(snap, buf_end - 1)
            } else {
                start_off
            };
            let anchor_range = snap.anchor_before(start_off)..snap.anchor_after(end_off);

            hunks.push(BufferDiffHunk {
                hunk_index,
                base_row_range: (old_r.start as u32)..(old_r.end as u32),
                buffer_row_range: buf_start..buf_end,
                anchor_range,
                old_lines: old_slice,
                new_lines: new_slice,
                kind,
                staged_matches_buffer: staged_matches,
            });
        }

        Self { hunks, row_status }
    }

    pub fn hunks(&self) -> &[BufferDiffHunk] {
        &self.hunks
    }

    pub fn gutter_status_for_row(&self, row: u32) -> Option<GutterDiffKind> {
        self.row_status.get(&row).copied()
    }

    pub fn gutter_entries(&self) -> Vec<(u32, GutterDiffKind)> {
        self.row_status.iter().map(|(&r, &k)| (r, k)).collect()
    }

    pub fn hunk_at_row(&self, row: u32) -> Option<&BufferDiffHunk> {
        self.hunks.iter().find(|h| {
            if h.buffer_row_range.is_empty() {
                h.buffer_row_range.start == row
                    || h.buffer_row_range.start.saturating_sub(1) == row
            } else {
                h.buffer_row_range.contains(&row)
            }
        })
    }

    /// Reverts `hunk_index` in `buf` back to `HEAD` (`old_lines`) as a single undoable transaction.
    pub fn revert_hunk_in_buffer(&self, buf: &mut CodeBuffer, hunk_index: usize) -> bool {
        let Some(hunk) = self.hunks.get(hunk_index) else {
            return false;
        };
        let snap = buf.snapshot();
        let text = snap.text();
        let mut cur_lines: Vec<String> = split_logical_lines(&text)
            .into_iter()
            .map(str::to_string)
            .collect();

        let start = (hunk.buffer_row_range.start as usize).min(cur_lines.len());
        let end = (hunk.buffer_row_range.end as usize)
            .min(cur_lines.len())
            .max(start);
        cur_lines.splice(start..end, hunk.old_lines.iter().cloned());

        let had_trailing_newline = text.ends_with('\n');
        let mut rebuilt = cur_lines.join("\n");
        if had_trailing_newline && !rebuilt.is_empty() {
            rebuilt.push('\n');
        }
        buf.edit_transactional([(0..buf.len(), rebuilt)]);
        true
    }
}

fn normalize_lf(raw: &str) -> String {
    if raw.contains('\r') {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.to_string()
    }
}

fn split_logical_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    trimmed.split('\n').collect()
}

fn slice_appears_near(haystack: &[&str], needle: &[String], hint: usize) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let lo = hint.saturating_sub(4);
    let hi = (hint + 4).min(haystack.len() - needle.len());
    (lo..=hi).any(|pos| {
        haystack[pos..pos + needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(a, b)| *a == b.as_str())
    })
}

fn row_start_offset(snap: &BufferSnapshot, row: u32) -> usize {
    if row >= snap.row_count() {
        snap.len()
    } else {
        Point::new(row, 0).to_offset(snap)
    }
}

fn row_end_offset(snap: &BufferSnapshot, row: u32) -> usize {
    if row + 1 < snap.row_count() {
        Point::new(row + 1, 0).to_offset(snap).saturating_sub(1)
    } else {
        snap.len()
    }
}

/// Computes exact changed `(old_range, new_range)` line hunks using prefix/suffix trimming + LCS DP.
fn diff_line_slices<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut prefix = 0usize;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut old_end = old.len();
    let mut new_end = new.len();
    while old_end > prefix && new_end > prefix && old[old_end - 1] == new[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    if old_end == prefix && new_end == prefix {
        return Vec::new();
    }
    let o_mid = &old[prefix..old_end];
    let n_mid = &new[prefix..new_end];
    if o_mid.len().saturating_mul(n_mid.len()) > 250_000 {
        return vec![(prefix..old_end, prefix..new_end)];
    }

    let m = o_mid.len();
    let n = n_mid.len();
    let stride = n + 1;
    let mut dp = vec![0u32; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if o_mid[i] == n_mid[j] {
                1 + dp[(i + 1) * stride + (j + 1)]
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }

    let mut hunks = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < m || j < n {
        if i < m && j < n && o_mid[i] == n_mid[j] {
            i += 1;
            j += 1;
            continue;
        }
        let h_old_start = i;
        let h_new_start = j;
        while i < m || j < n {
            if i < m && j < n && o_mid[i] == n_mid[j] {
                break;
            }
            if i < m && (j == n || dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)]) {
                i += 1;
            } else {
                j += 1;
            }
        }
        hunks.push((
            (prefix + h_old_start)..(prefix + i),
            (prefix + h_new_start)..(prefix + j),
        ));
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_diff_tracks_staged_modified_added_deleted_and_reverts_single_hunk() {
        let head = "fn one() {}\nfn two() {\n    old_call();\n}\nfn three() {}\n";
        let index = "fn one() {}\nfn two() {\n    staged_call();\n}\nfn three() {}\n";
        let working =
            "fn one() {}\nfn two() {\n    staged_call();\n}\nfn three() {}\nfn four() {}\n";

        let mut buf = CodeBuffer::new(working);
        let diff = BufferDiff::compute(Some(head), Some(index), &buf.snapshot());
        assert_eq!(diff.hunks().len(), 2);
        assert_eq!(diff.gutter_status_for_row(2), Some(GutterDiffKind::StagedModified));
        assert_eq!(diff.gutter_status_for_row(5), Some(GutterDiffKind::Added));

        assert!(diff.revert_hunk_in_buffer(&mut buf, 1));
        assert_eq!(buf.text(), index);
        assert!(buf.undo());
        assert_eq!(buf.text(), working);
    }
}
