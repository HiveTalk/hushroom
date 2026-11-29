//! Staged-edit commit, dirty-prefix conflict guard, and path relocation/removal helpers
//! for [`super::BufferStore`] (`anthos_buffer::store_paths`).

use std::path::Path;

use anthos_contracts::FsMTime;

use crate::code_buffer::{CodeBuffer, LineEnding};
use crate::store::{BufferStore, StoreEntry};

const MAX_COMMIT_BYTES: u64 = 16 * 1024 * 1024;

impl BufferStore {
    /// Returns the first open dirty UI buffer path matching `rel_prefix` (either the exact file
    /// or any nested file under directory `rel_prefix/...`).
    pub fn dirty_ui_path_under_prefix(&self, rel_prefix: &str) -> Option<String> {
        let norm = Self::norm_key(rel_prefix);
        if norm.is_empty() {
            return None;
        }
        let dir_prefix = format!("{norm}/");
        let guard = self.entries.lock().ok()?;
        for (k, entry) in guard.iter() {
            if entry.ui_open && entry.ui_dirty && (k == &norm || k.starts_with(&dir_prefix)) {
                return Some(k.clone());
            }
        }
        None
    }

    /// Commits a previously staged unified edit (`expected_original -> proposed`, both LF-normalized)
    /// atomically through [`BufferStore`], enforcing:
    /// 1. Dirty UI buffer protection (`has_dirty_ui_buffer` refuses to clobber unsaved Studio tabs).
    /// 2. Optimistic concurrency check against live disk contents (`disk_lf == expected_original`).
    /// 3. Lossless `CRLF` vs `LF` line-ending preservation.
    /// 4. Automatic `base_buffer` & `agent_disk_updated` synchronization for clean open UI tabs.
    pub fn commit_staged_edit(
        &self,
        abs_path: &Path,
        rel_path: &str,
        expected_original: &str,
        proposed: &str,
    ) -> Result<FsMTime, String> {
        let key = Self::norm_key(rel_path);
        let mut guard = self.entries.lock().map_err(|_| "BufferStore poisoned")?;

        if let Some(entry) = guard.get(&key)
            && entry.ui_open
            && entry.ui_dirty
        {
            return Err(format!(
                "Conflict: `{key}` has unsaved edits open in Code IDE — save or discard them before applying."
            ));
        }

        let mut line_ending = LineEnding::Unix;
        if self.fs.exists(abs_path) {
            let (raw_disk, _) = self.fs.read_text_lossless(abs_path, MAX_COMMIT_BYTES)?;
            line_ending = LineEnding::detect(&raw_disk);
            let disk_lf = raw_disk.replace("\r\n", "\n");
            let exp_lf = expected_original.replace("\r\n", "\n");
            let prop_lf = proposed.replace("\r\n", "\n");
            if disk_lf != exp_lf && disk_lf != prop_lf {
                return Err(format!(
                    "Conflict: `{key}` changed on disk since this edit was staged."
                ));
            }
        } else if !expected_original.is_empty() {
            return Err(format!(
                "Conflict: `{key}` was deleted on disk since this edit was staged."
            ));
        }

        let prop_lf = proposed.replace("\r\n", "\n");
        if prop_lf.is_empty() && !expected_original.is_empty() && self.fs.exists(abs_path) {
            // Note: empty `proposed` on an existing file writes an empty file unless deleted via `delete_path`;
            // preserve standard file write behavior here.
        }
        let mut buf = CodeBuffer::new(prop_lf);
        buf.set_line_ending(line_ending);
        let disk_payload = buf.to_disk_string();
        let mtime = self.fs.write_atomic(abs_path, disk_payload.as_bytes())?;
        buf.mark_saved();
        buf.set_disk_mtime(Some(mtime));

        match guard.get_mut(&key) {
            Some(entry) => {
                entry.staged = None;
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

        Ok(mtime)
    }

    /// Removes cached/staged entries matching `rel_prefix` (exact file or directory prefix) after
    /// a `delete_path` operation, preserving any open dirty UI buffer as a safety invariant.
    pub fn remove_path_entries(&self, rel_prefix: &str) {
        let norm = Self::norm_key(rel_prefix);
        if norm.is_empty() {
            return;
        }
        let dir_prefix = format!("{norm}/");
        if let Ok(mut guard) = self.entries.lock() {
            guard.retain(|k, entry| {
                if k == &norm || k.starts_with(&dir_prefix) {
                    entry.ui_open && entry.ui_dirty
                } else {
                    true
                }
            });
        }
    }

    /// Relocates cached/open entries from `from_rel` (or `from_rel/...`) to `to_rel` (or `to_rel/...`)
    /// after an atomic `move_path` operation.
    pub fn relocate_path_entries(&self, from_rel: &str, to_rel: &str) {
        let from_norm = Self::norm_key(from_rel);
        let to_norm = Self::norm_key(to_rel);
        if from_norm.is_empty() || to_norm.is_empty() || from_norm == to_norm {
            return;
        }
        let from_prefix = format!("{from_norm}/");
        let Ok(mut guard) = self.entries.lock() else {
            return;
        };
        let keys_to_move: Vec<String> = guard
            .keys()
            .filter(|k| *k == &from_norm || k.starts_with(&from_prefix))
            .cloned()
            .collect();
        for old_key in keys_to_move {
            if let Some(entry) = guard.remove(&old_key) {
                let new_key = if old_key == from_norm {
                    to_norm.clone()
                } else {
                    format!("{to_norm}/{}", &old_key[from_prefix.len()..])
                };
                guard.insert(new_key, entry);
            }
        }
    }
}
