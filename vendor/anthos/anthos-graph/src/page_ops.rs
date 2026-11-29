//! Page metadata parity helpers: favorites, recent pages, tag removal, and schema inheritance
//! (`deps/db/src/logseq/db/frontend/class.cljs:70-104`).

use std::cmp::Reverse;
use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::outliner::set_prop;

impl Graph {
    /// True if `eid` has `builtin::PROP_FAVORITE == true` and is not recycled.
    pub fn is_favorite(&self, eid: Eid) -> bool {
        !self.is_recycled(eid)
            && self
                .node(eid)
                .and_then(|n| n.prop(builtin::PROP_FAVORITE))
                .is_some_and(|v| matches!(v, Value::Bool(true)))
    }

    /// Sets or clears `builtin::PROP_FAVORITE` inside an undo step without mutating content.
    pub fn set_favorite(&mut self, eid: Eid, fav: bool) -> bool {
        if eid < builtin::FIRST_USER || self.is_recycled(eid) || self.node(eid).is_none() {
            return false;
        }
        if self.is_favorite(eid) == fav {
            return false;
        }
        let next = fav.then_some(Value::Bool(true));
        self.transact(|g| g.edit(eid, |n| set_prop(&mut n.props, builtin::PROP_FAVORITE, next)))
    }

    /// Toggles `builtin::PROP_FAVORITE` on `eid` and returns the new boolean state.
    pub fn toggle_favorite(&mut self, eid: Eid) -> bool {
        let target = !self.is_favorite(eid);
        if self.set_favorite(eid, target) {
            target
        } else {
            self.is_favorite(eid)
        }
    }

    /// All non-recycled favorited pages/entities ordered alphabetically by title.
    pub fn favorites(&self) -> Vec<Eid> {
        let mut out: Vec<Eid> = self
            .referrers(builtin::PROP_FAVORITE)
            .iter()
            .copied()
            .chain(self.pages())
            .filter(|&e| self.is_favorite(e))
            .collect();
        out.sort_unstable();
        out.dedup();
        out.sort_by_key(|&e| (self.display_title(e).to_lowercase(), e));
        out
    }

    /// Detaches structural tag `tag_eid` from `eid` and rebuilds references.
    pub fn remove_tag_eid(&mut self, eid: Eid, tag_eid: Eid) -> bool {
        if eid < builtin::FIRST_USER || !self.node(eid).is_some_and(|n| n.tags.contains(&tag_eid)) {
            return false;
        }
        self.transact(|g| {
            let edited = g.edit(eid, |n| n.tags.retain(|&t| t != tag_eid));
            if edited {
                g.rebuild_refs(eid);
            }
            edited
        })
    }

    /// Ordered property EIDs declared on `eid`'s structural tags and their `Extends` ancestors
    /// (`class.cljs:70-104`).
    pub fn schema_properties_for_entity(&self, eid: Eid) -> Vec<Eid> {
        let Some(node) = self.node(eid) else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut ordered = Vec::new();
        for &tag in &node.tags {
            for cls in self.class_ancestors(tag) {
                if let Some(val) = self.node(cls).and_then(|c| c.prop(builtin::PROP_CLASS_PROPS)) {
                    for prop_eid in val.ref_targets() {
                        if self.node(prop_eid).is_some() && seen.insert(prop_eid) {
                            ordered.push(prop_eid);
                        }
                    }
                }
            }
        }
        ordered
    }

    /// Up to `limit` non-recycled user note pages ordered by latest activity timestamp descending.
    pub fn recent_pages(&self, limit: usize) -> Vec<Eid> {
        if limit == 0 {
            return Vec::new();
        }
        let mut scored: Vec<(Reverse<u64>, Eid)> = self
            .pages()
            .filter(|&p| {
                !self.is_whiteboard(p)
                    && self.node(p).is_some_and(|n| {
                        !n.tags.contains(&builtin::CLASS_PROPERTY)
                    })
            })
            .filter_map(|p| {
                let page_ts = self.node(p)?.updated_at;
                let max_ts = self
                    .outline(p, true)
                    .into_iter()
                    .filter_map(|(e, _)| self.node(e).map(|n| n.updated_at))
                    .fold(page_ts, u64::max);
                Some((Reverse(max_ts), p))
            })
            .collect();
        scored.sort();
        scored.into_iter().take(limit).map(|(_, p)| p).collect()
    }
}
