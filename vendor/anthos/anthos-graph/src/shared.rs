//! Thread-safe shared graph handle (`SharedGraph`) and atomic delta application/reversion.

use std::sync::{Arc, RwLock};

use crate::graph::{Graph, GraphDelta};

impl Graph {
    /// Runs `f` while capturing all net `(eid, before, after)` changes without affecting undo/redo.
    pub fn observe_delta<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (R, GraphDelta) {
        if self.tap.is_some() {
            return (f(self), Vec::new());
        }
        self.tap = Some((Vec::new(), std::collections::HashMap::new()));
        let out = f(self);
        let delta: GraphDelta = self
            .tap
            .take()
            .map(|(tx, _)| tx)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.1 != c.2)
            .collect();
        (out, delta)
    }

    /// Applies post-states from a [`GraphDelta`] directly without pushing an undo transaction.
    pub fn apply_delta_no_history(&mut self, delta: &GraphDelta) {
        for (eid, _, after) in delta {
            self.put(*eid, after.clone());
        }
    }

    /// Applies an external [`GraphDelta`] inside a single undoable transaction on this graph.
    pub fn apply_external_delta(&mut self, delta: &GraphDelta) {
        if delta.is_empty() {
            return;
        }
        self.transact(|g| {
            for (eid, _, after) in delta {
                g.put(*eid, after.clone());
            }
        });
    }

    /// Reverts a previously applied [`GraphDelta`] inside a single undoable transaction.
    pub fn revert_delta(&mut self, delta: &GraphDelta) {
        if delta.is_empty() {
            return;
        }
        self.transact(|g| {
            for (eid, before, _) in delta.iter().rev() {
                g.put(*eid, before.clone());
            }
        });
    }
}

/// Concurrent in-process handle to a [`Graph`], avoiding per-turn full-graph clones.
#[derive(Clone, Default)]
pub struct SharedGraph(Arc<RwLock<Graph>>);

impl SharedGraph {
    pub fn new(graph: Graph) -> Self {
        Self(Arc::new(RwLock::new(graph)))
    }

    pub fn read<R>(&self, f: impl FnOnce(&Graph) -> R) -> R {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn write<R>(&self, f: impl FnOnce(&mut Graph) -> R) -> R {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    pub fn write_with_delta<R>(&self, f: impl FnOnce(&mut Graph) -> R) -> (R, GraphDelta) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        guard.transact_with_delta(f)
    }

    pub fn replace(&self, graph: Graph) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        *guard = graph;
    }
}

impl std::fmt::Debug for SharedGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedGraph").finish()
    }
}
