//! GPU-free `SumTree`-backed [`MultiBuffer`] stitching anchored excerpts across `N` workspace files.
//!
//! Absorbs Zed's `crates/multi_buffer` core invariants into a pure `L2` substrate (`0` `gpui` deps):
//! - Each [`ExcerptEntry`] pins `start_anchor..end_anchor` (`Bias::Left..Bias::Right`) inside an
//!   `O(1)`-cloneable [`BufferSnapshot`], so upstream or interior buffer edits automatically shift
//!   or grow excerpt bounds without manual line-number arithmetic.
//! - `SumTree<ExcerptEntry>` summarizes virtual display rows (`VirtualRowDim`), providing `O(log N)`
//!   random seeks (`row_to_location`) and `O(log N + K)` viewport slices (`rows_in_range`).
//! - Overlapping or adjacent ranges in the same file coalesce automatically, and `edit_excerpt_line`
//!   writes directly back through [`crate::BufferStore`].

mod ops;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use sum_tree::{Bias, ContextLessSummary, Dimension, Item, SumTree};

use crate::code_buffer::{Anchor, BufferSnapshot, Point, ToPoint};

/// Stable identifier assigned to an excerpt within a [`MultiBuffer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExcerptId(pub u64);

/// Input specification for constructing coalesced multi-file excerpts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcerptRangeSpec {
    pub rel_path: String,
    pub start_line_1based: u32,
    pub end_line_1based: u32,
}

impl ExcerptRangeSpec {
    pub fn new(rel_path: impl Into<String>, start_line_1based: u32, end_line_1based: u32) -> Self {
        Self {
            rel_path: rel_path.into(),
            start_line_1based,
            end_line_1based,
        }
    }
}

/// Public metadata describing a single resolved excerpt inside a [`MultiBuffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcerptMeta {
    pub id: ExcerptId,
    pub rel_path: String,
    pub start_line_1based: u32,
    pub end_line_1based: u32,
    pub line_count: u32,
    pub total_file_lines: u32,
    pub has_header: bool,
}

/// Resolved virtual row inside a [`MultiBuffer`] (`O(log N)` via [`MultiBuffer::row_to_location`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MultiBufferRow {
    /// File/range header banner preceding an excerpt.
    ExcerptHeader {
        excerpt_id: ExcerptId,
        rel_path: String,
        start_line_1based: u32,
        end_line_1based: u32,
        total_file_lines: u32,
    },
    /// Concrete 1-based line projected from the underlying [`BufferSnapshot`].
    BufferLine {
        excerpt_id: ExcerptId,
        rel_path: String,
        file_line_1based: u32,
        text: String,
    },
}

#[derive(Clone)]
pub(crate) struct ExcerptEntry {
    pub(crate) id: ExcerptId,
    pub(crate) rel_path: Arc<str>,
    pub(crate) start_anchor: Anchor,
    pub(crate) end_anchor: Anchor,
    pub(crate) snapshot: BufferSnapshot,
    pub(crate) has_header: bool,
    pub(crate) cached_line_count: u32,
}

impl ExcerptEntry {
    pub(crate) fn resolved_row_bounds(&self) -> (u32, u32) {
        let max_row = self.snapshot.row_count().saturating_sub(1);
        let s = self.start_anchor.to_point(&self.snapshot).row.min(max_row);
        let e = self
            .end_anchor
            .to_point(&self.snapshot)
            .row
            .max(s)
            .min(max_row);
        (s, e)
    }

    pub(crate) fn recompute_cached_lines(&mut self) {
        let (s, e) = self.resolved_row_bounds();
        self.cached_line_count = (e - s + 1).max(1);
    }

    pub(crate) fn total_virtual_rows(&self) -> u32 {
        u32::from(self.has_header) + self.cached_line_count
    }

    pub(crate) fn to_meta(&self) -> ExcerptMeta {
        let (s, e) = self.resolved_row_bounds();
        ExcerptMeta {
            id: self.id,
            rel_path: self.rel_path.to_string(),
            start_line_1based: s + 1,
            end_line_1based: e + 1,
            line_count: e - s + 1,
            total_file_lines: self.snapshot.row_count().max(1),
            has_header: self.has_header,
        }
    }

    pub(crate) fn resolve_local_row(&self, local_row: u32) -> Option<MultiBufferRow> {
        let (start_row, end_row) = self.resolved_row_bounds();
        let total_file_lines = self.snapshot.row_count().max(1);
        if self.has_header {
            if local_row == 0 {
                return Some(MultiBufferRow::ExcerptHeader {
                    excerpt_id: self.id,
                    rel_path: self.rel_path.to_string(),
                    start_line_1based: start_row + 1,
                    end_line_1based: end_row + 1,
                    total_file_lines,
                });
            }
        }
        let content_offset = local_row.checked_sub(u32::from(self.has_header))?;
        let file_row = start_row.saturating_add(content_offset);
        if file_row > end_row {
            return None;
        }
        let line_len = self.snapshot.line_len(file_row);
        let text: String = self
            .snapshot
            .text_for_range(Point::new(file_row, 0)..Point::new(file_row, line_len))
            .collect();
        Some(MultiBufferRow::BufferLine {
            excerpt_id: self.id,
            rel_path: self.rel_path.to_string(),
            file_line_1based: file_row + 1,
            text,
        })
    }
}

/// Subtree summary stored at every internal B-tree node of `SumTree<ExcerptEntry>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExcerptSummary {
    pub total_rows: u32,
    pub excerpt_count: usize,
    pub max_excerpt_id: u64,
}

impl ContextLessSummary for ExcerptSummary {
    fn zero() -> Self {
        Self {
            total_rows: 0,
            excerpt_count: 0,
            max_excerpt_id: 0,
        }
    }

    fn add_summary(&mut self, other: &Self) {
        self.total_rows = self.total_rows.saturating_add(other.total_rows);
        self.excerpt_count += other.excerpt_count;
        self.max_excerpt_id = self.max_excerpt_id.max(other.max_excerpt_id);
    }
}

impl Item for ExcerptEntry {
    type Summary = ExcerptSummary;

    fn summary(&self, (): ()) -> Self::Summary {
        ExcerptSummary {
            total_rows: self.total_virtual_rows(),
            excerpt_count: 1,
            max_excerpt_id: self.id.0,
        }
    }
}

/// Additive virtual-row dimension enabling `O(log N)` cursor seeks over [`MultiBuffer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct VirtualRowDim(pub u32);

impl<'a> Dimension<'a, ExcerptSummary> for VirtualRowDim {
    fn zero((): ()) -> Self {
        Self(0)
    }

    fn add_summary(&mut self, summary: &'a ExcerptSummary, (): ()) {
        self.0 = self.0.saturating_add(summary.total_rows);
    }
}

/// Multi-file excerpt buffer backed by `SumTree<ExcerptEntry>`.
#[derive(Clone, Default)]
pub struct MultiBuffer {
    pub(crate) tree: SumTree<ExcerptEntry>,
}

impl MultiBuffer {
    pub fn new() -> Self {
        Self {
            tree: SumTree::default(),
        }
    }

    /// Total virtual rows across all headers and excerpt lines (`O(1)` from root summary).
    pub fn total_rows(&self) -> u32 {
        self.tree.summary().total_rows
    }

    /// Number of coalesced excerpts currently mounted (`O(1)` from root summary).
    pub fn excerpt_count(&self) -> usize {
        self.tree.summary().excerpt_count
    }

    pub fn is_empty(&self) -> bool {
        self.excerpt_count() == 0
    }

    /// Returns resolved metadata for every excerpt in display order.
    pub fn excerpts(&self) -> Vec<ExcerptMeta> {
        self.tree.iter().map(ExcerptEntry::to_meta).collect()
    }

    /// Translates `virtual_row` (`0..total_rows()`) to its exact header or `(ExcerptId, path, line)`
    /// in `O(log N)` via `SumTree` cursor seeking.
    pub fn row_to_location(&self, virtual_row: u32) -> Option<MultiBufferRow> {
        if virtual_row >= self.total_rows() {
            return None;
        }
        let mut cursor = self.tree.cursor::<VirtualRowDim>(());
        cursor.seek(&VirtualRowDim(virtual_row), Bias::Right);
        let entry = cursor.item()?;
        let start_vrow = cursor.start().0;
        let local = virtual_row.saturating_sub(start_vrow);
        entry.resolve_local_row(local)
    }

    /// Extracts virtual rows in `[start_vrow, end_vrow)` in `O(log N + K)` using a single `SumTree`
    /// seek followed by sequential leaf traversal.
    pub fn rows_in_range(&self, start_vrow: u32, end_vrow: u32) -> Vec<(u32, MultiBufferRow)> {
        let total = self.total_rows();
        let start = start_vrow.min(total);
        let end = end_vrow.min(total);
        if start >= end {
            return Vec::new();
        }

        let mut out = Vec::with_capacity((end - start) as usize);
        let mut cursor = self.tree.cursor::<VirtualRowDim>(());
        cursor.seek(&VirtualRowDim(start), Bias::Right);

        let mut cur_vrow = start;
        while cur_vrow < end {
            let Some(entry) = cursor.item() else {
                break;
            };
            let entry_start = cursor.start().0;
            let entry_end = entry_start.saturating_add(entry.total_virtual_rows());
            while cur_vrow < entry_end && cur_vrow < end {
                let local = cur_vrow.saturating_sub(entry_start);
                if let Some(resolved) = entry.resolve_local_row(local) {
                    out.push((cur_vrow, resolved));
                }
                cur_vrow += 1;
            }
            if cur_vrow >= entry_end {
                cursor.next();
            }
        }
        out
    }
}
