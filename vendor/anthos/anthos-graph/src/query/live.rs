//! Watch-key-indexed live query cache that incrementally invalidates only matching queries.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use crate::graph::{Graph, GraphDelta};
use crate::model::Eid;

use super::ast::{parse_query, Query};
use super::deps::{affected_keys, watch_keys, WatchKey};
use super::eval::QueryCtx;

pub type LiveQueryId = u64;

const MAX_AD_HOC_ENTRIES: usize = 64;

struct LiveEntry {
    dsl: String,
    parsed: Query,
    ctx: QueryCtx,
    watches: BTreeSet<WatchKey>,
    cached: Vec<Eid>,
    recompute_count: usize,
    sticky: bool,
    last_used_seq: u64,
}

#[derive(Default)]
struct LiveQueriesInner {
    next_id: LiveQueryId,
    seq: u64,
    last_revision: Option<u64>,
    entries: HashMap<LiveQueryId, LiveEntry>,
    ad_hoc_index: HashMap<(String, Option<u32>, Option<Eid>), LiveQueryId>,
}

/// Concurrent handle to active and cached live graph queries.
#[derive(Clone, Default)]
pub struct LiveQueries {
    inner: Arc<Mutex<LiveQueriesInner>>,
}

impl LiveQueries {
    pub fn register(&self, g: &Graph, dsl: &str, ctx: QueryCtx) -> Result<LiveQueryId, String> {
        let parsed = parse_query(dsl)?;
        let watches = watch_keys(g, &parsed, ctx);
        let cached = g.query_with_ctx(&parsed, ctx);
        let mut inner = self.inner.lock().expect("LiveQueries mutex poisoned");
        inner.next_id += 1;
        inner.seq += 1;
        inner.last_revision = Some(g.revision());
        let id = inner.next_id;
        let seq = inner.seq;
        inner.entries.insert(
            id,
            LiveEntry {
                dsl: dsl.to_string(),
                parsed,
                ctx,
                watches,
                cached,
                recompute_count: 1,
                sticky: true,
                last_used_seq: seq,
            },
        );
        Ok(id)
    }

    pub fn unregister(&self, id: LiveQueryId) -> bool {
        let mut inner = self.inner.lock().expect("LiveQueries mutex poisoned");
        if let Some(removed) = inner.entries.remove(&id) {
            if !removed.sticky {
                inner.ad_hoc_index.remove(&(removed.dsl, removed.ctx.today, removed.ctx.current_page));
            }
            true
        } else {
            false
        }
    }

    pub fn results(&self, id: LiveQueryId) -> Option<Vec<Eid>> {
        self.inner.lock().expect("LiveQueries mutex poisoned").entries.get(&id).map(|e| e.cached.clone())
    }

    pub fn recompute_count(&self, id: LiveQueryId) -> usize {
        self.inner.lock().expect("LiveQueries mutex poisoned").entries.get(&id).map_or(0, |e| e.recompute_count)
    }

    pub fn watches(&self, id: LiveQueryId) -> BTreeSet<WatchKey> {
        self.inner
            .lock()
            .expect("LiveQueries mutex poisoned")
            .entries
            .get(&id)
            .map_or_else(BTreeSet::new, |e| e.watches.clone())
    }

    /// Re-evaluates only queries whose [`WatchKey`] set intersects `affected_keys(g, delta)`.
    pub fn poll(&self, g: &Graph, delta: &GraphDelta) -> Vec<LiveQueryId> {
        let dirty = affected_keys(g, delta);
        let mut inner = self.inner.lock().expect("LiveQueries mutex poisoned");
        inner.last_revision = Some(g.revision());
        if dirty.is_empty() {
            return Vec::new();
        }
        let mut recomputed = Vec::new();
        for (&id, entry) in &mut inner.entries {
            if entry.watches.iter().any(|w| dirty.contains(w)) {
                entry.watches = watch_keys(g, &entry.parsed, entry.ctx);
                entry.cached = g.query_with_ctx(&entry.parsed, entry.ctx);
                entry.recompute_count += 1;
                recomputed.push(id);
            }
        }
        recomputed.sort_unstable();
        recomputed
    }

    /// Evaluates `(dsl, ctx)` using the live cache when populated on `g.revision()`.
    pub fn eval_cached(&self, g: &Graph, dsl: &str, ctx: QueryCtx) -> Result<Vec<Eid>, String> {
        let key = (dsl.to_string(), ctx.today, ctx.current_page);
        let rev = g.revision();
        let mut inner = self.inner.lock().expect("LiveQueries mutex poisoned");
        let stale_rev = inner.last_revision != Some(rev);
        if !stale_rev && let Some(&id) = inner.ad_hoc_index.get(&key) {
            let next_seq = inner.seq + 1;
            inner.seq = next_seq;
            if let Some(entry) = inner.entries.get_mut(&id) {
                entry.last_used_seq = next_seq;
                return Ok(entry.cached.clone());
            }
        }

        let parsed = parse_query(dsl)?;
        let watches = watch_keys(g, &parsed, ctx);
        let cached = g.query_with_ctx(&parsed, ctx);
        inner.last_revision = Some(rev);

        if let Some(&id) = inner.ad_hoc_index.get(&key) {
            let next_seq = inner.seq + 1;
            inner.seq = next_seq;
            if let Some(entry) = inner.entries.get_mut(&id) {
                entry.parsed = parsed;
                entry.ctx = ctx;
                entry.watches = watches;
                entry.cached = cached.clone();
                entry.recompute_count += 1;
                entry.last_used_seq = next_seq;
                return Ok(cached);
            }
        }

        if inner.ad_hoc_index.len() >= MAX_AD_HOC_ENTRIES
            && let Some((evict_k, evict_id)) = inner
                .ad_hoc_index
                .iter()
                .filter_map(|(k, &eid)| inner.entries.get(&eid).map(|e| (k.clone(), eid, e.last_used_seq)))
                .min_by_key(|(_, _, s)| *s)
                .map(|(k, eid, _)| (k, eid))
        {
            inner.ad_hoc_index.remove(&evict_k);
            inner.entries.remove(&evict_id);
        }

        inner.next_id += 1;
        inner.seq += 1;
        let id = inner.next_id;
        let seq = inner.seq;
        inner.ad_hoc_index.insert(key, id);
        inner.entries.insert(
            id,
            LiveEntry {
                dsl: dsl.to_string(),
                parsed,
                ctx,
                watches,
                cached: cached.clone(),
                recompute_count: 1,
                sticky: false,
                last_used_seq: seq,
            },
        );
        Ok(cached)
    }
}
