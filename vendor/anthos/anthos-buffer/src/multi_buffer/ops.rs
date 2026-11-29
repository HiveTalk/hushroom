//! Coalescing constructors, CRDT [`Anchor`] snapshot refresh, excerpt expansion, and
//! [`BufferStore`] write-through mutations for [`MultiBuffer`].

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use sum_tree::SumTree;

use crate::code_buffer::{BufferSnapshot, Point};
use crate::store::{BufferMutationOp, BufferMutationResult, BufferStore};

use super::{ExcerptEntry, ExcerptId, ExcerptRangeSpec, MultiBuffer};

impl MultiBuffer {
    /// Builds a [`MultiBuffer`] from pre-loaded `(rel_path, snapshot, start_line_1based, end_line_1based)`
    /// tuples, expanding each range by `context_lines` and coalescing overlapping or adjacent
    /// excerpts within the same file while preserving first-seen file order.
    pub fn from_snapshots(
        items: Vec<(String, BufferSnapshot, u32, u32)>,
        context_lines: u32,
        has_headers: bool,
    ) -> Self {
        let mut file_order: Vec<String> = Vec::new();
        let mut grouped: BTreeMap<String, (BufferSnapshot, Vec<(u32, u32)>)> = BTreeMap::new();

        for (raw_rel, snap, start_1, end_1) in items {
            let rel = norm_rel(&raw_rel);
            if rel.is_empty() {
                continue;
            }
            let total_lines = snap.row_count().max(1);
            let s1 = start_1.max(1).min(total_lines);
            let e1 = end_1.max(s1).min(total_lines);
            let exp_s = s1.saturating_sub(context_lines).max(1);
            let exp_e = e1.saturating_add(context_lines).min(total_lines);

            if !grouped.contains_key(&rel) {
                file_order.push(rel.clone());
            }
            let bucket = grouped
                .entry(rel)
                .or_insert_with(|| (snap.clone(), Vec::new()));
            bucket.0 = snap;
            bucket.1.push((exp_s, exp_e));
        }

        let mut next_id = 1u64;
        let mut entries = Vec::new();

        for rel in file_order {
            let Some((snap, mut ranges)) = grouped.remove(&rel) else {
                continue;
            };
            ranges.sort_by_key(|&(s, e)| (s, e));
            let coalesced = coalesce_1based_ranges(&ranges);
            let rel_arc: Arc<str> = Arc::from(rel.as_str());

            for (s1, e1) in coalesced {
                let s_row = s1 - 1;
                let e_row = e1 - 1;
                let start_anchor = snap.anchor_before(Point::new(s_row, 0));
                let end_anchor = snap.anchor_after(Point::new(e_row, snap.line_len(e_row)));
                let id = ExcerptId(next_id);
                next_id += 1;
                entries.push(ExcerptEntry {
                    id,
                    rel_path: rel_arc.clone(),
                    start_anchor,
                    end_anchor,
                    snapshot: snap.clone(),
                    has_header: has_headers,
                    cached_line_count: (e_row - s_row + 1).max(1),
                });
            }
        }

        Self {
            tree: SumTree::from_iter(entries, ()),
        }
    }

    /// Loads snapshots through [`BufferStore`] (preferring live dirty/staged overlays over disk)
    /// and constructs a coalesced multi-file [`MultiBuffer`].
    pub fn from_file_ranges(
        buffers: &BufferStore,
        workspace_root: &Path,
        specs: &[ExcerptRangeSpec],
        context_lines: u32,
        max_bytes: u64,
    ) -> Self {
        let mut loaded = Vec::with_capacity(specs.len());
        let mut snap_cache: BTreeMap<String, BufferSnapshot> = BTreeMap::new();

        for spec in specs {
            let rel = norm_rel(&spec.rel_path);
            if rel.is_empty() {
                continue;
            }
            let snap = if let Some(cached) = snap_cache.get(&rel) {
                cached.clone()
            } else {
                let abs = workspace_root.join(&rel);
                let resolved = if let Some(ov) = buffers.overlay_snapshot(&rel) {
                    ov
                } else {
                    let Ok(s) = buffers.read_snapshot(&abs, &rel, max_bytes) else {
                        continue;
                    };
                    s
                };
                snap_cache.insert(rel.clone(), resolved.clone());
                resolved
            };
            loaded.push((rel, snap, spec.start_line_1based, spec.end_line_1based));
        }

        Self::from_snapshots(loaded, context_lines, true)
    }

    /// Updates every excerpt matching `rel_path` with `new_snapshot` (from the same CRDT buffer
    /// lineage), resolving `start_anchor..end_anchor` against `new_snapshot` so upstream/interior
    /// line edits automatically update virtual row counts!
    pub fn sync_buffer_snapshot(&mut self, rel_path: &str, new_snapshot: BufferSnapshot) -> bool {
        let target = norm_rel(rel_path);
        let mut updated = false;
        let mut entries: Vec<ExcerptEntry> = self.tree.iter().cloned().collect();
        for entry in &mut entries {
            if entry.rel_path.as_ref() == target {
                entry.snapshot = new_snapshot.clone();
                entry.recompute_cached_lines();
                updated = true;
            }
        }
        if updated {
            let coalesced = coalesce_touching_entries(entries);
            self.tree = SumTree::from_iter(coalesced, ());
        }
        updated
    }

    /// Refreshes all mounted excerpts from `buffers` + `workspace_root`, preserving CRDT
    /// [`Anchor`] bounds across edits made via [`BufferStore`].
    pub fn refresh_from_buffers(
        &mut self,
        buffers: &BufferStore,
        workspace_root: &Path,
        max_bytes: u64,
    ) {
        if self.is_empty() {
            return;
        }
        let mut snap_cache: BTreeMap<String, BufferSnapshot> = BTreeMap::new();
        let mut entries: Vec<ExcerptEntry> = self.tree.iter().cloned().collect();
        for entry in &mut entries {
            let rel = entry.rel_path.as_ref();
            let snap_opt = if let Some(c) = snap_cache.get(rel) {
                Some(c.clone())
            } else {
                let abs = workspace_root.join(rel);
                let res = buffers
                    .overlay_snapshot(rel)
                    .or_else(|| buffers.read_snapshot(&abs, rel, max_bytes).ok());
                if let Some(ref s) = res {
                    snap_cache.insert(rel.to_string(), s.clone());
                }
                res
            };
            if let Some(new_snap) = snap_opt {
                if new_snap.remote_id() == entry.snapshot.remote_id() {
                    entry.snapshot = new_snap;
                    entry.recompute_cached_lines();
                } else {
                    // Fallback if buffer was completely recreated with a new `BufferId`: clamp old line range.
                    let (old_s, old_e) = entry.resolved_row_bounds();
                    let max_r = new_snap.row_count().saturating_sub(1);
                    let s = old_s.min(max_r);
                    let e = old_e.max(s).min(max_r);
                    entry.start_anchor = new_snap.anchor_before(Point::new(s, 0));
                    entry.end_anchor = new_snap.anchor_after(Point::new(e, new_snap.line_len(e)));
                    entry.snapshot = new_snap;
                    entry.recompute_cached_lines();
                }
            }
        }
        let coalesced = coalesce_touching_entries(entries);
        self.tree = SumTree::from_iter(coalesced, ());
    }

    /// Expands `id` outward by `extra_above` / `extra_below` lines within its file snapshot and
    /// automatically coalesces adjacent excerpts in the same file if they now touch or overlap.
    pub fn expand_excerpt(&mut self, id: ExcerptId, extra_above: u32, extra_below: u32) -> bool {
        let mut entries: Vec<ExcerptEntry> = self.tree.iter().cloned().collect();
        let mut changed = false;
        for entry in &mut entries {
            if entry.id == id {
                let (cur_s, cur_e) = entry.resolved_row_bounds();
                let max_row = entry.snapshot.row_count().saturating_sub(1);
                let new_s = cur_s.saturating_sub(extra_above);
                let new_e = cur_e.saturating_add(extra_below).min(max_row);
                if new_s != cur_s || new_e != cur_e {
                    entry.start_anchor = entry.snapshot.anchor_before(Point::new(new_s, 0));
                    entry.end_anchor = entry
                        .snapshot
                        .anchor_after(Point::new(new_e, entry.snapshot.line_len(new_e)));
                    entry.recompute_cached_lines();
                    changed = true;
                }
                break;
            }
        }
        if changed {
            let coalesced = coalesce_touching_entries(entries);
            self.tree = SumTree::from_iter(coalesced, ());
        }
        changed
    }

    /// Writes an edit to `file_line_1based` inside excerpt `id` directly through `buffers`
    /// (`BufferMutationOp::ReplaceLine`) and refreshes all excerpts in that file so CRDT anchors
    /// and virtual row offsets stay 100% synchronized.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_excerpt_line(
        &mut self,
        buffers: &BufferStore,
        workspace_root: &Path,
        id: ExcerptId,
        file_line_1based: u32,
        replacement_line: &str,
        allow_disk_write: bool,
        max_bytes: u64,
    ) -> Result<BufferMutationResult, String> {
        let entry = self
            .tree
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| format!("Excerpt {:?} not found in MultiBuffer", id))?;
        let (s_row, e_row) = entry.resolved_row_bounds();
        if file_line_1based < s_row + 1 || file_line_1based > e_row + 1 {
            return Err(format!(
                "Line {file_line_1based} lies outside excerpt {:?} ({}..={})",
                id,
                s_row + 1,
                e_row + 1
            ));
        }

        let rel = entry.rel_path.to_string();
        let abs = workspace_root.join(&rel);
        let result = buffers.apply_agent_mutation(
            &abs,
            &rel,
            BufferMutationOp::ReplaceLine {
                line_1based: file_line_1based,
                replacement_line,
            },
            allow_disk_write,
            max_bytes,
        )?;
        self.refresh_from_buffers(buffers, workspace_root, max_bytes);
        Ok(result)
    }
}

fn norm_rel(raw: &str) -> String {
    raw.replace('\\', "/")
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn coalesce_1based_ranges(sorted: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(sorted.len());
    for &(s, e) in sorted {
        if let Some(last) = out.last_mut()
            && s <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(e);
        } else {
            out.push((s, e));
        }
    }
    out
}

fn coalesce_touching_entries(entries: Vec<ExcerptEntry>) -> Vec<ExcerptEntry> {
    let mut out: Vec<ExcerptEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(prev) = out.last_mut()
            && prev.rel_path == entry.rel_path
            && prev.has_header == entry.has_header
            && prev.snapshot.remote_id() == entry.snapshot.remote_id()
        {
            let (ps, pe) = prev.resolved_row_bounds();
            let (cs, ce) = entry.resolved_row_bounds();
            if cs <= pe.saturating_add(1) {
                if ce > pe {
                    prev.end_anchor = entry.end_anchor;
                }
                if cs < ps {
                    prev.start_anchor = entry.start_anchor;
                }
                prev.recompute_cached_lines();
                continue;
            }
        }
        out.push(entry);
    }
    out
}
