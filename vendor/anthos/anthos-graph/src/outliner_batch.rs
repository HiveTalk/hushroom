//! Multi-block atomic deletion and batch property assignment
//! (`deps/outliner/src/logseq/outliner/op.cljs:86-93`).

use std::collections::BTreeMap;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::outliner::{add_unique, set_prop};
use crate::validate::{validate_property_title_str, GraphError};

impl Graph {
    /// Permanently deletes all top-level selected blocks in one undo step.
    pub fn delete_blocks(&mut self, selection: &[Eid]) -> bool {
        let top = self.top_level_selection(selection);
        if top.is_empty() {
            return false;
        }
        self.transact(|g| {
            for b in top {
                g.remove_subtree(b);
            }
            true
        })
    }

    /// Validates and sets (or removes with `None`) property `key` across `selection` in one undo step (`op.cljs:86-93`).
    pub fn batch_set_property(
        &mut self,
        selection: &[Eid],
        key: &str,
        value: Option<Value>,
    ) -> Result<usize, GraphError> {
        let trimmed = key.trim();
        let existing_key = self.page_by_name(trimmed);
        if existing_key.is_none() {
            validate_property_title_str(trimmed)?;
        }
        let mut seen = BTreeMap::new();
        for &e in selection {
            if e < builtin::FIRST_USER {
                return Err(GraphError::BuiltInImmutable);
            }
            if self.node(e).is_none() || self.is_recycled(e) {
                return Err(GraphError::InvalidTarget);
            }
            if let (Some(pe), Some(v)) = (existing_key, value.as_ref()) {
                self.validate_prop_value(e, pe, v)?;
            }
            seen.entry(e).or_insert(());
        }
        let targets: Vec<Eid> = seen.into_keys().collect();
        if targets.is_empty() {
            return Ok(0);
        }
        self.transact(|g| {
            let k = if let Some(pe) = existing_key {
                pe
            } else {
                let pe = g.page_checked(trimmed)?;
                g.edit(pe, |n| add_unique(&mut n.tags, builtin::CLASS_PROPERTY));
                pe
            };
            let mut count = 0usize;
            for eid in targets {
                if let Some(v) = value.as_ref() {
                    g.validate_prop_value(eid, k, v)?;
                }
                if k == builtin::PROP_STATUS && value.is_some() {
                    g.edit(eid, |n| add_unique(&mut n.tags, builtin::CLASS_TASK));
                }
                let edited = g.edit(eid, |n| set_prop(&mut n.props, k, value.clone()));
                if edited {
                    g.rebuild_refs(eid);
                    count += 1;
                }
            }
            Ok(count)
        })
    }

    pub fn batch_remove_property(&mut self, selection: &[Eid], key: &str) -> usize {
        self.batch_set_property(selection, key, None).unwrap_or(0)
    }
}
