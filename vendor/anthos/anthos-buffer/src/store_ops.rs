//! Mutation descriptors and buffer-level edit application helpers for [`super::BufferStore`].

use std::path::Path;

use anthos_contracts::FsMTime;

use crate::code_buffer::{BufferSnapshot, CodeBuffer, EditMatchError, LineEnding, Point, ToOffset};
use crate::store::{BufferStore, StoreEntry};

/// Single search-and-replace edit within an atomic batch.
#[derive(Clone, Copy, Debug)]
pub struct BufferEditSpec<'a> {
    pub target: &'a str,
    pub replacement: &'a str,
    pub line_hint: Option<u32>,
}

/// Mutation requested by an agent file tool (`write` vs `edit`).
pub enum BufferMutationOp<'a> {
    Write {
        content: &'a str,
    },
    EditExact {
        target: &'a str,
        replacement: &'a str,
    },
    EditFuzzy {
        target: &'a str,
        replacement: &'a str,
        line_hint: Option<u32>,
    },
    EditBatch {
        edits: &'a [BufferEditSpec<'a>],
    },
    /// Replaces a single 1-based line in-place via `edit_transactional`, preserving CRDT
    /// [`crate::code_buffer::Anchor`] lineage across [`crate::MultiBuffer`] excerpts.
    ReplaceLine {
        line_1based: u32,
        replacement_line: &'a str,
    },
}

impl BufferMutationOp<'_> {
    pub(super) fn requires_existing_file(&self) -> bool {
        !matches!(self, Self::Write { .. })
    }
}

/// Outcome of [`super::BufferStore::apply_agent_mutation`].
#[derive(Clone, Debug, PartialEq)]
pub enum BufferMutationResult {
    /// Mutation was composed in memory without touching disk (either `CoBuilder` mode or because
    /// the target file currently has unsaved dirty edits in an open UI tab).
    Staged {
        original: String,
        proposed: String,
        line_ending: LineEnding,
        protected_dirty_ui: bool,
    },
    /// Mutation was persisted atomically through [`anthos_contracts::WorkspaceFs::write_atomic`].
    WrittenToDisk {
        original: String,
        proposed: String,
        bytes_written: usize,
        mtime: FsMTime,
        line_ending: LineEnding,
    },
}

pub(super) fn apply_op_to_buffer(buf: &mut CodeBuffer, op: BufferMutationOp<'_>) -> Result<(), String> {
    match op {
        BufferMutationOp::Write { content } => {
            buf.set_text(content);
            Ok(())
        }
        BufferMutationOp::EditExact {
            target,
            replacement,
        } => buf
            .replace_unique_exact(target, replacement)
            .map(|_| ())
            .map_err(format_match_err),
        BufferMutationOp::EditFuzzy {
            target,
            replacement,
            line_hint,
        } => buf
            .replace_unique_fuzzy(target, replacement, line_hint)
            .map(|_| ())
            .map_err(format_match_err),
        BufferMutationOp::EditBatch { edits } => {
            if edits.is_empty() {
                return Err("`edits` array must not be empty.".to_string());
            }
            let mut candidate = buf.branch();
            for (idx, ed) in edits.iter().enumerate() {
                candidate
                    .replace_unique_fuzzy(ed.target, ed.replacement, ed.line_hint)
                    .map_err(|e| format!("edit #{}: {}", idx + 1, format_match_err(e)))?;
            }
            buf.set_text(candidate.snapshot().text());
            Ok(())
        }
        BufferMutationOp::ReplaceLine {
            line_1based,
            replacement_line,
        } => {
            let total = buf.line_count();
            if line_1based == 0 || line_1based > total {
                return Err(format!(
                    "`line_1based` ({line_1based}) is out of bounds for buffer with {total} line(s)."
                ));
            }
            let row = line_1based - 1;
            let snap = buf.snapshot();
            let start = Point::new(row, 0).to_offset(&snap);
            let end = Point::new(row, snap.line_len(row)).to_offset(&snap);
            let mut normalized = replacement_line.to_string();
            LineEnding::normalize(&mut normalized);
            buf.edit_transactional([(start..end, normalized)]);
            Ok(())
        }
    }
}

fn format_match_err(err: EditMatchError) -> String {
    match err {
        EditMatchError::EmptyTarget => "`target` must not be empty.".to_string(),
        EditMatchError::NotFound => {
            "`target` snippet did not match current file contents. Re-read the file around the target lines before editing.".to_string()
        }
        EditMatchError::Ambiguous { .. } => {
            "`target` matched multiple locations in file; include more surrounding context lines or pass `line_hint` to disambiguate.".to_string()
        }
    }
}

impl BufferStore {
    /// Returns the staged proposed text for `rel_path` if an in-memory staged overlay is active.
    pub fn staged_text(&self, rel_path: &str) -> Option<String> {
        let key = Self::norm_key(rel_path);
        let guard = self.entries.lock().ok()?;
        let entry = guard.get(&key)?;
        entry
            .staged
            .as_ref()
            .map(|st| st.working.snapshot().text())
    }

    /// Discards the transient staged overlay for `rel_path`, returning `true` if one existed.
    pub fn discard_staged(&self, rel_path: &str) -> bool {
        let key = Self::norm_key(rel_path);
        let Ok(mut guard) = self.entries.lock() else {
            return false;
        };
        guard
            .get_mut(&key)
            .and_then(|e| e.staged.take())
            .is_some()
    }

    /// Reverts `rel_path`'s cached/staged/dirty buffer state back to the latest contents on disk.
    pub fn restore_entry_from_fs(
        &self,
        abs_path: &Path,
        rel_path: &str,
        max_bytes: u64,
    ) -> Result<(String, Option<FsMTime>, LineEnding), String> {
        let key = Self::norm_key(rel_path);
        let (raw, mtime) = self.fs.read_text_lossless(abs_path, max_bytes)?;
        let mut buf = CodeBuffer::with_mtime(raw, Some(mtime));
        let lf_text = buf.snapshot().text();
        let line_ending = buf.line_ending();
        buf.mark_saved();
        let mut guard = self.entries.lock().map_err(|_| "BufferStore poisoned")?;
        match guard.get_mut(&key) {
            Some(entry) => {
                entry.staged = None;
                entry.ui_dirty = false;
                entry.base_buffer = buf;
                if entry.ui_open {
                    entry.agent_disk_updated = true;
                }
            }
            None => {
                guard.insert(
                    key,
                    StoreEntry {
                        base_buffer: buf,
                        ui_open: false,
                        ui_dirty: false,
                        staged: None,
                        agent_disk_updated: false,
                    },
                );
            }
        }
        Ok((lf_text, Some(mtime), line_ending))
    }

    /// Returns an `O(1)` in-memory [`BufferSnapshot`] if `rel_path` has a staged agent overlay
    /// or is currently open in a UI editor tab (avoiding stale disk reads during `grep`).
    pub fn overlay_snapshot(&self, rel_path: &str) -> Option<BufferSnapshot> {
        let key = Self::norm_key(rel_path);
        let guard = self.entries.lock().ok()?;
        let entry = guard.get(&key)?;
        if let Some(st) = &entry.staged {
            Some(st.working.snapshot())
        } else if entry.ui_open {
            Some(entry.base_buffer.snapshot())
        } else {
            None
        }
    }

    /// Returns `(rel_path, BufferSnapshot)` for all active staged or open UI entries so search tools
    /// (`grep`, `find_path`) discover newly staged files that do not yet exist on disk.
    pub fn active_overlay_entries(&self) -> Vec<(String, BufferSnapshot)> {
        let Ok(guard) = self.entries.lock() else {
            return Vec::new();
        };
        guard
            .iter()
            .filter_map(|(k, entry)| {
                if let Some(st) = &entry.staged {
                    Some((k.clone(), st.working.snapshot()))
                } else if entry.ui_open {
                    Some((k.clone(), entry.base_buffer.snapshot()))
                } else {
                    None
                }
            })
            .collect()
    }
}
