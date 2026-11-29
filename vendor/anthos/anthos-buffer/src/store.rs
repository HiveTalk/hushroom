//! Unified Multi-Actor [`BufferStore`] coordinating `Studio` UI buffers and `anthos-agent`
//! file tools (`read`, `write`, `edit`, `save_skill`) over [`WorkspaceFs`] without clobbering
//! dirty UI tabs or losing multi-step staged `CoBuilder` edits.

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anthos_contracts::{FsMTime, RealFs, WorkspaceFs};

use crate::code_buffer::{BufferSnapshot, CodeBuffer, LineEnding};
pub use crate::store_ops::{BufferEditSpec, BufferMutationOp, BufferMutationResult};
use crate::store_ops::apply_op_to_buffer;

pub(super) struct StagedOverlay {
    pub(super) original_text: String,
    pub(super) working: CodeBuffer,
}

pub(super) struct StoreEntry {
    pub(super) base_buffer: CodeBuffer,
    pub(super) ui_open: bool,
    pub(super) ui_dirty: bool,
    pub(super) staged: Option<StagedOverlay>,
    pub(super) agent_disk_updated: bool,
}

/// Thread-safe unified registry of open UI buffers and turn-scoped staged agent overlays.
#[derive(Clone)]
pub struct BufferStore {
    pub(super) fs: Arc<dyn WorkspaceFs>,
    pub(super) entries: Arc<Mutex<BTreeMap<String, StoreEntry>>>,
}

impl Default for BufferStore {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferStore {
    pub fn new() -> Self {
        Self::with_fs(Arc::new(RealFs))
    }

    pub fn with_fs(fs: Arc<dyn WorkspaceFs>) -> Self {
        Self {
            fs,
            entries: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn fs(&self) -> &Arc<dyn WorkspaceFs> {
        &self.fs
    }

    pub(super) fn norm_key(rel_path: &str) -> String {
        rel_path
            .replace('\\', "/")
            .trim()
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_string()
    }

    /// Forks an isolated `O(1)` turn store sharing [`WorkspaceFs`] and snapshotting all open UI
    /// buffers (`CodeBuffer::branch`) so a background agent turn sees live UI state and composes
    /// multi-step edits without holding locks across UI frames.
    pub fn fork_turn_store(&self) -> Self {
        let mut forked = BTreeMap::new();
        if let Ok(guard) = self.entries.lock() {
            for (k, entry) in guard.iter() {
                if entry.ui_open {
                    forked.insert(
                        k.clone(),
                        StoreEntry {
                            base_buffer: entry.base_buffer.branch(),
                            ui_open: true,
                            ui_dirty: entry.ui_dirty,
                            staged: None,
                            agent_disk_updated: false,
                        },
                    );
                }
            }
        }
        Self {
            fs: self.fs.clone(),
            entries: Arc::new(Mutex::new(forked)),
        }
    }

    /// Synchronizes an open `Studio` UI tab's live buffer state into the store.
    pub fn sync_ui_buffer(
        &self,
        rel_path: &str,
        lf_text: &str,
        line_ending: LineEnding,
        is_dirty: bool,
        mtime: Option<FsMTime>,
    ) {
        let key = Self::norm_key(rel_path);
        if key.is_empty() {
            return;
        }
        let mut buf = CodeBuffer::with_mtime(lf_text.to_string(), mtime);
        buf.set_line_ending(line_ending);
        if !is_dirty {
            buf.mark_saved();
        }
        if let Ok(mut guard) = self.entries.lock() {
            match guard.get_mut(&key) {
                Some(entry) => {
                    entry.base_buffer = buf;
                    entry.ui_open = true;
                    entry.ui_dirty = is_dirty;
                }
                None => {
                    guard.insert(
                        key,
                        StoreEntry {
                            base_buffer: buf,
                            ui_open: true,
                            ui_dirty: is_dirty,
                            staged: None,
                            agent_disk_updated: false,
                        },
                    );
                }
            }
        }
    }

    /// Marks a UI buffer tab closed in `Studio`.
    pub fn close_ui_buffer(&self, rel_path: &str) {
        let key = Self::norm_key(rel_path);
        if let Ok(mut guard) = self.entries.lock()
            && let Some(entry) = guard.get_mut(&key)
        {
            entry.ui_open = false;
            entry.ui_dirty = false;
        }
    }

    /// Returns `true` when `rel_path` is open in `Studio` with unsaved user modifications.
    pub fn has_dirty_ui_buffer(&self, rel_path: &str) -> bool {
        let key = Self::norm_key(rel_path);
        self.entries
            .lock()
            .ok()
            .and_then(|g| g.get(&key).map(|e| e.ui_open && e.ui_dirty))
            .unwrap_or(false)
    }

    /// Clears transient staged overlays while preserving registered UI buffers.
    pub fn clear_staged(&self) {
        if let Ok(mut guard) = self.entries.lock() {
            for entry in guard.values_mut() {
                entry.staged = None;
            }
        }
    }

    /// Drains `(rel_path, BufferSnapshot, Option<FsMTime>)` for clean open UI tabs updated on disk
    /// by an `Autonomous` agent turn.
    pub fn drain_agent_disk_updates(&self) -> Vec<(String, BufferSnapshot, Option<FsMTime>)> {
        let mut out = Vec::new();
        if let Ok(mut guard) = self.entries.lock() {
            for (k, entry) in guard.iter_mut() {
                if entry.agent_disk_updated {
                    entry.agent_disk_updated = false;
                    out.push((
                        k.clone(),
                        entry.base_buffer.snapshot(),
                        entry.base_buffer.disk_mtime(),
                    ));
                }
            }
        }
        out
    }

    /// Merges committed disk writes from a forked turn store back into the parent store so clean
    /// open UI buffers observe updated snapshots on the next frame.
    pub fn merge_disk_updates_from(&self, turn_store: &Self) {
        let updates = turn_store.drain_agent_disk_updates();
        if updates.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.entries.lock() {
            for (key, snap, mtime) in updates {
                if let Some(entry) = guard.get_mut(&key)
                    && entry.ui_open
                    && !entry.ui_dirty
                {
                    let mut buf = CodeBuffer::with_mtime(snap.text(), mtime);
                    buf.mark_saved();
                    entry.base_buffer = buf;
                    entry.agent_disk_updated = true;
                }
            }
        }
    }

    /// Reads an `O(1)` [`BufferSnapshot`] and observed [`FsMTime`] for `rel_path`.
    pub fn read_snapshot_with_mtime(
        &self,
        abs_path: &Path,
        rel_path: &str,
        max_bytes: u64,
    ) -> Result<(BufferSnapshot, Option<FsMTime>), String> {
        let key = Self::norm_key(rel_path);
        if let Ok(guard) = self.entries.lock()
            && let Some(entry) = guard.get(&key)
        {
            if let Some(st) = &entry.staged {
                return Ok((st.working.snapshot(), entry.base_buffer.disk_mtime()));
            }
            if entry.ui_open {
                let mt = entry
                    .base_buffer
                    .disk_mtime()
                    .or_else(|| self.fs.metadata(abs_path).ok().map(|m| m.mtime));
                return Ok((entry.base_buffer.snapshot(), mt));
            }
            if let Some(cached_mt) = entry.base_buffer.disk_mtime()
                && let Ok(meta) = self.fs.metadata(abs_path)
                && meta.mtime == cached_mt
            {
                return Ok((entry.base_buffer.snapshot(), Some(cached_mt)));
            }
        }

        let (raw, mtime) = self.fs.read_text_lossless(abs_path, max_bytes)?;
        let buf = CodeBuffer::with_mtime(raw, Some(mtime));
        let snap = buf.snapshot();
        if let Ok(mut guard) = self.entries.lock() {
            let entry = guard.entry(key).or_insert_with(|| StoreEntry {
                base_buffer: buf.branch(),
                ui_open: false,
                ui_dirty: false,
                staged: None,
                agent_disk_updated: false,
            });
            if !entry.ui_open && entry.staged.is_none() {
                entry.base_buffer = buf;
            }
        }
        Ok((snap, Some(mtime)))
    }

    /// Reads an `O(1)` [`BufferSnapshot`] for `rel_path`.
    pub fn read_snapshot(
        &self,
        abs_path: &Path,
        rel_path: &str,
        max_bytes: u64,
    ) -> Result<BufferSnapshot, String> {
        self.read_snapshot_with_mtime(abs_path, rel_path, max_bytes)
            .map(|(snap, _)| snap)
    }

    /// Synchronizes clean open/cached entries with restored disk state (e.g. after checkpoint restore
    /// or hunk rejection).
    pub fn reload_clean_entries_from_fs(&self, workspace_root: &Path, max_bytes: u64) {
        let Ok(mut guard) = self.entries.lock() else {
            return;
        };
        for (key, entry) in guard.iter_mut() {
            entry.staged = None;
            if entry.ui_open && entry.ui_dirty {
                continue;
            }
            let abs = workspace_root.join(key);
            if let Ok((raw, mtime)) = self.fs.read_text_lossless(&abs, max_bytes) {
                let mut buf = CodeBuffer::with_mtime(raw, Some(mtime));
                buf.mark_saved();
                entry.base_buffer = buf;
                if entry.ui_open {
                    entry.agent_disk_updated = true;
                }
            }
        }
    }

    /// Applies an agent `write` or `edit` operation through the store, composing sequential staged
    /// edits in memory and protecting dirty UI buffers from disk clobbering.
    pub fn apply_agent_mutation(
        &self,
        abs_path: &Path,
        rel_path: &str,
        op: BufferMutationOp<'_>,
        allow_disk_write: bool,
        max_bytes: u64,
    ) -> Result<BufferMutationResult, String> {
        let key = Self::norm_key(rel_path);
        let mut guard = self.entries.lock().map_err(|_| "BufferStore poisoned")?;

        if !guard.contains_key(&key) {
            match self.fs.read_text_lossless(abs_path, max_bytes) {
                Ok((raw, mtime)) => {
                    guard.insert(
                        key.clone(),
                        StoreEntry {
                            base_buffer: CodeBuffer::with_mtime(raw, Some(mtime)),
                            ui_open: false,
                            ui_dirty: false,
                            staged: None,
                            agent_disk_updated: false,
                        },
                    );
                }
                Err(err) => {
                    if op.requires_existing_file() || self.fs.exists(abs_path) {
                        return Err(err);
                    }
                    guard.insert(
                        key.clone(),
                        StoreEntry {
                            base_buffer: CodeBuffer::new(""),
                            ui_open: false,
                            ui_dirty: false,
                            staged: None,
                            agent_disk_updated: false,
                        },
                    );
                }
            }
        }

        let entry = guard.get_mut(&key).expect("entry inserted");
        let must_stage = !allow_disk_write || (entry.ui_open && entry.ui_dirty);

        if must_stage {
            let overlay = entry.staged.get_or_insert_with(|| StagedOverlay {
                original_text: entry.base_buffer.snapshot().text(),
                working: entry.base_buffer.branch(),
            });
            apply_op_to_buffer(&mut overlay.working, op)?;
            return Ok(BufferMutationResult::Staged {
                original: overlay.original_text.clone(),
                proposed: overlay.working.snapshot().text(),
                line_ending: overlay.working.line_ending(),
                protected_dirty_ui: entry.ui_open && entry.ui_dirty,
            });
        }

        let mut working = entry
            .staged
            .take()
            .map(|st| st.working)
            .unwrap_or_else(|| entry.base_buffer.branch());
        let original = entry.base_buffer.snapshot().text();
        apply_op_to_buffer(&mut working, op)?;

        let disk_payload = working.to_disk_string();
        let mtime = self.fs.write_atomic(abs_path, disk_payload.as_bytes())?;
        let bytes_written = disk_payload.len();
        let proposed = working.snapshot().text();
        let line_ending = working.line_ending();
        working.mark_saved();
        working.set_disk_mtime(Some(mtime));
        entry.base_buffer = working;
        if entry.ui_open {
            entry.agent_disk_updated = true;
        }

        Ok(BufferMutationResult::WrittenToDisk {
            original,
            proposed,
            bytes_written,
            mtime,
            line_ending,
        })
    }
}
