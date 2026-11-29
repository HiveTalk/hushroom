//! Foundational CRDT & `SumTree`-backed code buffer (`CodeBuffer`) for Anthos.
//!
//! Wraps Zed's `zed_text::Buffer`, `BufferSnapshot`, `Rope`, Lamport `Anchor`s,
//! `LineEnding`, `FsMTime`, and transactional `UndoMap` into an ergonomic GPU-free primitive
//! shared by `CodeEditor` UI views and `anthos-agent` file/diff tools.

#[cfg(test)]
mod tests;

use std::fmt::{self, Write as _};
use std::ops::{Deref, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anthos_contracts::FsMTime;

pub use clock::ReplicaId;
pub use rope::{OffsetUtf16, Point, PointUtf16, Rope, TextSummary};
pub use streaming_diff::{CharOperation, LineDiff, LineOperation, StreamingDiff};
pub use sum_tree::{Bias, SumTree};
pub use zed_text::{
    Anchor, Buffer as RawTextBuffer, BufferId, BufferSnapshot, LineEnding, OffsetRangeExt, Patch,
    Selection, ToOffset, ToPoint, TransactionId,
};

use crate::fuzzy_edit::{apply_fuzzy_edit, find_exact_matches, FuzzyEditOutcome};

static NEXT_BUFFER_ID: AtomicU64 = AtomicU64::new(1);

fn next_buffer_id() -> BufferId {
    let raw = NEXT_BUFFER_ID.fetch_add(1, Ordering::Relaxed).max(1);
    BufferId::new(raw).expect("non-zero BufferId")
}

/// Errors returned when resolving an exact target snippet inside a [`CodeBuffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditMatchError {
    /// `old_text` was empty; use [`CodeBuffer::edit_transactional`] for pure insertions.
    EmptyTarget,
    /// `old_text` did not match any contiguous span in the buffer.
    NotFound,
    /// `old_text` matched multiple locations (`>= 2`); caller must include more surrounding lines.
    Ambiguous { match_count_at_least: usize },
}

impl fmt::Display for EditMatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyTarget => write!(f, "target `old_text` must not be empty"),
            Self::NotFound => write!(f, "target `old_text` was not found in buffer"),
            Self::Ambiguous {
                match_count_at_least,
            } => write!(
                f,
                "target `old_text` matched at least {match_count_at_least} locations; include more context lines to disambiguate"
            ),
        }
    }
}

impl std::error::Error for EditMatchError {}

/// Transactional, `SumTree`/`Rope`-backed text buffer with bias-aware [`Anchor`]s,
/// `O(1)` background snapshots, lossless `LF`/`CRLF` round-tripping, `FsMTime` tracking,
/// and zero-clone undo/redo.
pub struct CodeBuffer {
    inner: RawTextBuffer,
    saved_version: clock::Global,
    saved_snapshot: BufferSnapshot,
    disk_mtime: Option<FsMTime>,
}

impl CodeBuffer {
    /// Creates a local [`CodeBuffer`], automatically detecting `LF` vs `CRLF` line endings
    /// and normalizing internal `Rope` storage to `\n`.
    pub fn new(base_text: impl Into<String>) -> Self {
        Self::with_id_and_replica(next_buffer_id(), ReplicaId::LOCAL, base_text)
    }

    /// Creates a [`CodeBuffer`] stamped with a known [`FsMTime`] from [`anthos_contracts::WorkspaceFs`].
    pub fn with_mtime(base_text: impl Into<String>, mtime: Option<FsMTime>) -> Self {
        let mut buf = Self::new(base_text);
        buf.disk_mtime = mtime;
        buf
    }

    /// Creates a [`CodeBuffer`] with an explicit [`BufferId`] and [`ReplicaId`].
    pub fn with_id_and_replica(
        buffer_id: BufferId,
        replica_id: ReplicaId,
        base_text: impl Into<String>,
    ) -> Self {
        let inner = RawTextBuffer::new(replica_id, buffer_id, base_text);
        let saved_version = inner.version();
        let saved_snapshot = inner.snapshot().clone();
        Self {
            inner,
            saved_version,
            saved_snapshot,
            disk_mtime: None,
        }
    }

    /// Branches an independent copy of this buffer in `O(1)` via structural `Arc` sharing.
    pub fn branch(&self) -> Self {
        Self {
            inner: self.inner.branch(),
            saved_version: self.saved_version.clone(),
            saved_snapshot: self.saved_snapshot.clone(),
            disk_mtime: self.disk_mtime,
        }
    }

    pub fn disk_mtime(&self) -> Option<FsMTime> {
        self.disk_mtime
    }

    pub fn set_disk_mtime(&mut self, mtime: Option<FsMTime>) {
        self.disk_mtime = mtime;
    }

    /// Returns `true` when visible fragments differ from the last saved version (`O(log N)` via `UndoMap`).
    pub fn is_dirty(&self) -> bool {
        self.inner.snapshot().has_edits_since(&self.saved_version)
    }

    /// Marks the current buffer state as saved (`is_dirty() == false`) in `O(1)`.
    pub fn mark_saved(&mut self) {
        self.inner.finalize_last_transaction();
        self.saved_version = self.inner.version();
        self.saved_snapshot = self.inner.snapshot().clone();
    }

    /// Borrows the `O(1)` immutable [`BufferSnapshot`] captured at initial load or last [`Self::mark_saved`].
    pub fn saved_snapshot(&self) -> &BufferSnapshot {
        &self.saved_snapshot
    }

    /// Applies interactive typing/deletion edits with automatic 300ms keystroke coalescing.
    pub fn edit_interactive<R, I, S, T>(&mut self, edits: R) -> Option<TransactionId>
    where
        R: IntoIterator<IntoIter = I>,
        I: ExactSizeIterator<Item = (Range<S>, T)>,
        S: ToOffset,
        T: Into<Arc<str>>,
    {
        let tx = self.inner.start_transaction();
        self.inner.edit(edits);
        self.inner.end_transaction().map(|(id, _)| id).or(tx)
    }

    /// Replaces the entire buffer contents as a single isolated undoable transaction.
    pub fn set_text(&mut self, next_text: impl Into<String>) {
        let raw = next_text.into();
        if raw.contains("\r\n") {
            self.inner.set_line_ending(LineEnding::Windows);
        }
        let mut normalized = raw;
        LineEnding::normalize(&mut normalized);
        let cur_len = self.inner.len();
        self.edit_transactional([(0..cur_len, normalized)]);
    }

    pub fn can_undo(&self) -> bool {
        self.inner.peek_undo_stack().is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.inner.peek_redo_stack().is_some()
    }

    pub fn undo_with_cursor(&mut self) -> Option<usize> {
        let (tx_id, _) = self.inner.undo()?;
        let cursor = self
            .inner
            .edited_ranges_for_transaction_id::<usize>(tx_id)
            .last()
            .map(|r| r.end)
            .unwrap_or_else(|| self.inner.len());
        Some(cursor.min(self.inner.len()))
    }

    pub fn redo_with_cursor(&mut self) -> Option<usize> {
        let (tx_id, _) = self.inner.redo()?;
        let cursor = self
            .inner
            .edited_ranges_for_transaction_id::<usize>(tx_id)
            .last()
            .map(|r| r.end)
            .unwrap_or_else(|| self.inner.len());
        Some(cursor.min(self.inner.len()))
    }

    pub fn snapshot(&self) -> BufferSnapshot {
        self.inner.snapshot().clone()
    }

    pub fn raw(&self) -> &RawTextBuffer {
        &self.inner
    }

    pub fn raw_mut(&mut self) -> &mut RawTextBuffer {
        &mut self.inner
    }

    pub fn line_count(&self) -> u32 {
        self.inner.row_count()
    }

    pub fn line_ending(&self) -> LineEnding {
        self.inner.line_ending()
    }

    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.inner.set_line_ending(line_ending);
    }

    pub fn to_disk_string(&self) -> String {
        let snap = self.inner.snapshot();
        match snap.line_ending() {
            LineEnding::Unix => snap.text(),
            LineEnding::Windows => {
                let extra = snap.max_point().row as usize;
                let mut out = String::with_capacity(snap.len() + extra);
                for chunk in snap.text_for_range(0..snap.len()) {
                    let mut rest = chunk;
                    while let Some(nl) = rest.find('\n') {
                        out.push_str(&rest[..nl]);
                        out.push_str("\r\n");
                        rest = &rest[nl + 1..];
                    }
                    out.push_str(rest);
                }
                out
            }
        }
    }

    pub fn edit_transactional<R, I, S, T>(&mut self, edits: R) -> Option<TransactionId>
    where
        R: IntoIterator<IntoIter = I>,
        I: ExactSizeIterator<Item = (Range<S>, T)>,
        S: ToOffset,
        T: Into<Arc<str>>,
    {
        self.inner.finalize_last_transaction();
        let tx = self.inner.start_transaction();
        self.inner.edit(edits);
        let ended = self.inner.end_transaction().map(|(id, _)| id);
        self.inner.finalize_last_transaction();
        ended.or(tx)
    }

    pub fn replace_unique_exact(
        &mut self,
        old_text: &str,
        new_text: &str,
    ) -> Result<Range<Anchor>, EditMatchError> {
        let mut needle = old_text.to_string();
        LineEnding::normalize(&mut needle);
        if needle.is_empty() {
            return Err(EditMatchError::EmptyTarget);
        }

        let matches = find_exact_matches(self.inner.snapshot(), &needle, 2);
        let [matched_range] = matches.as_slice() else {
            return if matches.is_empty() {
                Err(EditMatchError::NotFound)
            } else {
                Err(EditMatchError::Ambiguous {
                    match_count_at_least: matches.len(),
                })
            };
        };

        let mut replacement = new_text.to_string();
        LineEnding::normalize(&mut replacement);
        let start_offset = matched_range.start;
        let new_len = replacement.len();

        self.edit_transactional([(matched_range.clone(), replacement)]);
        let start_anchor = self.inner.anchor_before(start_offset);
        let end_anchor = self.inner.anchor_after(start_offset + new_len);
        Ok(start_anchor..end_anchor)
    }

    /// Resolves `old_text` uniquely via KMP exact scan or ambiguity-safe DP fuzzy alignment,
    /// automatically reindenting `new_text` when indentation drifted.
    pub fn replace_unique_fuzzy(
        &mut self,
        old_text: &str,
        new_text: &str,
        line_hint: Option<u32>,
    ) -> Result<FuzzyEditOutcome, EditMatchError> {
        apply_fuzzy_edit(self, old_text, new_text, line_hint)
    }

    pub fn undo(&mut self) -> bool {
        self.inner.undo().is_some()
    }

    pub fn redo(&mut self) -> bool {
        self.inner.redo().is_some()
    }

    pub fn read_numbered_lines(&self, start_line: Option<u32>, end_line: Option<u32>) -> String {
        read_snapshot_numbered_lines(self.inner.snapshot(), start_line, end_line)
    }
}

impl Deref for CodeBuffer {
    type Target = BufferSnapshot;

    fn deref(&self) -> &Self::Target {
        self.inner.snapshot()
    }
}

pub fn read_snapshot_numbered_lines(
    snapshot: &BufferSnapshot,
    start_line: Option<u32>,
    end_line: Option<u32>,
) -> String {
    if snapshot.is_empty() {
        return String::new();
    }
    let total_lines = snapshot.row_count();
    let start_1 = start_line.unwrap_or(1).max(1).min(total_lines);
    let end_1 = end_line.unwrap_or(total_lines).max(start_1).min(total_lines);

    let start_row = start_1 - 1;
    let end_row = end_1 - 1;
    let range_start = Point::new(start_row, 0);
    let range_end = if end_row + 1 < total_lines {
        Point::new(end_row + 1, 0)
    } else {
        snapshot.max_point()
    };

    let mut out = String::new();
    let mut line_no = start_1;
    let mut at_line_start = true;

    for chunk in snapshot.text_for_range(range_start..range_end) {
        let mut rest = chunk;
        while !rest.is_empty() {
            if at_line_start {
                let _ = write!(out, "{line_no:>6}\t");
                at_line_start = false;
            }
            match rest.find('\n') {
                Some(nl) => {
                    out.push_str(&rest[..=nl]);
                    line_no = line_no.saturating_add(1);
                    at_line_start = true;
                    rest = &rest[nl + 1..];
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    out
}
