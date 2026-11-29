//! Tag classes, `Extends` inheritance, and class default property resolution
//! (`deps/db/src/logseq/db/frontend/class.cljs:16-104`, `rules.cljc:14-25,263-295`).

use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::outliner::{add_unique, set_prop};
use crate::validate::GraphError;

impl Graph {
    /// Creates (or promotes) a user tag/class page tagged with `builtin::CLASS_TAG`.
    pub fn define_class(&mut self, name: &str) -> Result<Eid, GraphError> {
        let trimmed = name.trim();
        self.validate_new_page_title(trimmed, false)?;
        let eid = self.transact(|g| {
            let ce = g.page_checked(trimmed)?;
            g.edit(ce, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
            if trimmed.contains('/') {
                g.ensure_namespace_parents(ce, trimmed, true);
            }
            Ok::<Eid, GraphError>(ce)
        })?;
        Ok(eid)
    }

    /// Declares `child_class extends parent_class` (`PROP_EXTENDS`), enforcing cycle and built-in guards
    /// (`validate.cljs:201-242`).
    pub fn add_class_extends(&mut self, child_class: Eid, parent_class: Eid) -> Result<bool, GraphError> {
        if child_class < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        let (Some(child), Some(parent)) = (self.node(child_class), self.node(parent_class)) else {
            return Err(GraphError::InvalidTarget);
        };
        if !child.is_page() || !parent.is_page() {
            return Err(GraphError::InvalidTarget);
        }
        if child_class == parent_class || self.class_ancestors(parent_class).contains(&child_class) {
            return Err(GraphError::ExtendsCycle);
        }
        let changed = self.transact(|g| {
            g.edit(child_class, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
            if parent_class >= builtin::FIRST_USER {
                g.edit(parent_class, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
            }
            let edited = g.edit(child_class, |n| {
                let mut parents = n
                    .prop(builtin::PROP_EXTENDS)
                    .map_or_else(Vec::new, |v| match v {
                        Value::Many(vs) => vs.clone(),
                        other => vec![other.clone()],
                    });
                let entry = Value::Ref(parent_class);
                if !parents.contains(&entry) {
                    parents.push(entry);
                }
                set_prop(&mut n.props, builtin::PROP_EXTENDS, Some(Value::Many(parents)));
            });
            g.rebuild_refs(child_class);
            edited
        });
        Ok(changed)
    }

    /// Attaches a property to `class_eid`'s schema (`PROP_CLASS_PROPS`).
    pub fn add_class_property(&mut self, class_eid: Eid, prop_eid: Eid) -> Result<bool, GraphError> {
        if class_eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        if !self.node(class_eid).is_some_and(|n| n.is_page())
            || !self.node(prop_eid).is_some_and(|n| n.tags.contains(&builtin::CLASS_PROPERTY))
        {
            return Err(GraphError::InvalidTarget);
        }
        let changed = self.transact(|g| {
            g.edit(class_eid, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
            let edited = g.edit(class_eid, |n| {
                let mut props = n
                    .prop(builtin::PROP_CLASS_PROPS)
                    .map_or_else(Vec::new, |v| match v {
                        Value::Many(vs) => vs.clone(),
                        other => vec![other.clone()],
                    });
                let entry = Value::Ref(prop_eid);
                if !props.contains(&entry) {
                    props.push(entry);
                }
                set_prop(&mut n.props, builtin::PROP_CLASS_PROPS, Some(Value::Many(props)));
            });
            g.rebuild_refs(class_eid);
            edited
        });
        Ok(changed)
    }

    pub fn class_parents(&self, class_eid: Eid) -> Vec<Eid> {
        self.node(class_eid)
            .and_then(|n| n.prop(builtin::PROP_EXTENDS))
            .map_or_else(Vec::new, Value::ref_targets)
    }

    /// All ancestor classes including `class_eid` itself (`PROP_EXTENDS` transitive closure).
    pub fn class_ancestors(&self, class_eid: Eid) -> Vec<Eid> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![class_eid];
        while let Some(cur) = stack.pop() {
            if seen.insert(cur) {
                for parent in self.class_parents(cur) {
                    if !seen.contains(&parent) {
                        stack.push(parent);
                    }
                }
            }
        }
        seen.into_iter().collect()
    }

    /// `class_eid` plus every transitive subclass extending it (`PROP_EXTENDS`).
    pub fn class_descendants(&self, class_eid: Eid) -> Vec<Eid> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![class_eid];
        while let Some(cur) = stack.pop() {
            if seen.insert(cur) {
                for &r in self.referrers(cur) {
                    if !seen.contains(&r) && self.class_parents(r).contains(&cur) {
                        stack.push(r);
                    }
                }
            }
        }
        seen.into_iter().collect()
    }

    /// True when `eid` directly carries `class_eid` or a subclass extending `class_eid`.
    pub fn is_instance_of(&self, eid: Eid, class_eid: Eid) -> bool {
        let Some(node) = self.node(eid) else { return false };
        node.tags
            .iter()
            .any(|&t| t == class_eid || self.class_ancestors(t).contains(&class_eid))
    }

    /// Explicit property on `eid`, or `prop_schema(prop_eid).default_value` inherited via any class in
    /// `node.tags` (and its `PROP_EXTENDS` ancestors) that declares `prop_eid` in `PROP_CLASS_PROPS`
    /// (`query_dsl_test.cljs:270-353`).
    pub fn effective_property(&self, eid: Eid, prop_eid: Eid) -> Option<Value> {
        let node = self.node(eid)?;
        if let Some(explicit) = node.prop(prop_eid) {
            return Some(explicit.clone());
        }
        let default = self.prop_schema(prop_eid).default_value?;
        for &tag in &node.tags {
            for cls in self.class_ancestors(tag) {
                if self
                    .node(cls)
                    .and_then(|c| c.prop(builtin::PROP_CLASS_PROPS))
                    .is_some_and(|v| v.ref_targets().contains(&prop_eid))
                {
                    return Some(default);
                }
            }
        }
        None
    }

    /// Attaches an existing page/tag entity `tag_eid` to `eid` and rebuilds references.
    pub fn add_tag_eid(&mut self, eid: Eid, tag_eid: Eid) -> bool {
        if eid < builtin::FIRST_USER
            || self.node(eid).is_none()
            || !self.node(tag_eid).is_some_and(|n| n.is_page())
        {
            return false;
        }
        self.transact(|g| {
            if tag_eid >= builtin::FIRST_USER {
                g.edit(tag_eid, |n| {
                    n.auto_created = false;
                    add_unique(&mut n.tags, builtin::CLASS_TAG);
                });
            }
            let edited = g.edit(eid, |n| add_unique(&mut n.tags, tag_eid));
            if edited {
                g.rebuild_refs(eid);
            }
            edited
        })
    }

    /// Resolves (or defines) class `tag_title` and attaches it structurally to `eid`.
    pub fn add_tag(&mut self, eid: Eid, tag_title: &str) -> Result<Eid, GraphError> {
        if eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        if self.node(eid).is_none() {
            return Err(GraphError::InvalidTarget);
        }
        let trimmed = tag_title.trim();
        let tag_eid = match self.page_by_name(trimmed) {
            Some(existing) => existing,
            None => self.define_class(trimmed)?,
        };
        let _ = self.add_tag_eid(eid, tag_eid);
        Ok(tag_eid)
    }
}
