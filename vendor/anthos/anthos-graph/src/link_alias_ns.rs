//! Block embed links (`Node.link`), symmetric page aliases, and `a/b/c` namespace hierarchies
//! (`deps/outliner/src/logseq/outliner/{pipeline.cljs:121-132,property.cljs:736-764,page.cljs:291-381}`).

use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::outliner::{add_unique, set_prop};
use crate::validate::GraphError;

impl Graph {
    // ---- block embeds (:block/link) --------------------------------------------------------

    /// Links a block directly to an embedded target page or block (`Node.link`), registering it in
    /// the referrer / backlink index while keeping inline tags out of `(tags ...)` queries.
    pub fn set_block_link(&mut self, eid: Eid, target: Option<Eid>) -> Result<bool, GraphError> {
        if eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        let Some(node) = self.node(eid) else {
            return Err(GraphError::InvalidTarget);
        };
        if node.is_page() {
            return Err(GraphError::InvalidTarget);
        }
        if let Some(t) = target
            && (t == eid || self.node(t).is_none())
        {
            return Err(GraphError::InvalidTarget);
        }
        let edited = self.transact(|g| {
            let changed = g.edit(eid, |n| n.link = target);
            g.rebuild_refs(eid);
            changed
        });
        Ok(edited)
    }

    pub fn block_link(&self, eid: Eid) -> Option<Eid> {
        self.node(eid).and_then(|n| n.link)
    }

    /// Reassigns `eid`'s UUID while enforcing uniqueness across all indexed nodes (`block.cljs:745-771`).
    pub fn set_node_uuid(&mut self, eid: Eid, uuid: u128) -> bool {
        if eid < builtin::FIRST_USER || self.node(eid).is_none() {
            return false;
        }
        if self.by_uuid(uuid).is_some_and(|other| other != eid) {
            return false;
        }
        self.transact(|g| g.edit(eid, |n| n.uuid = uuid))
    }

    // ---- symmetric page aliases (property.cljs:736-764) ----------------------------------

    /// Validates Logseq's 4 alias ownership rules (`property.cljs:736-764`).
    pub(crate) fn validate_alias_pair(&self, page: Eid, alias_eid: Eid) -> Result<(), GraphError> {
        if page < builtin::FIRST_USER || alias_eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        if page == alias_eid {
            return Err(GraphError::AliasConflict("page cannot alias itself".into()));
        }
        let (Some(pn), Some(an)) = (self.node(page), self.node(alias_eid)) else {
            return Err(GraphError::InvalidTarget);
        };
        if !pn.is_page() || !an.is_page() || pn.journal_day.is_some() || an.journal_day.is_some() {
            return Err(GraphError::AliasConflict("aliases must be non-journal user pages".into()));
        }
        if let Some(owner) = self.alias_owner(alias_eid)
            && owner != page
        {
            return Err(GraphError::AliasConflict("page is already an alias of another page".into()));
        }
        if an.prop(builtin::PROP_ALIAS).is_some_and(|v| !v.ref_targets().is_empty()) {
            return Err(GraphError::AliasConflict("page that owns aliases cannot become an alias".into()));
        }
        if self.alias_owner(page).is_some() {
            return Err(GraphError::AliasConflict("alias page cannot own its own aliases".into()));
        }
        Ok(())
    }

    /// Creates or resolves `alias_title` as an alias of `page`.
    pub fn add_page_alias(&mut self, page: Eid, alias_title: &str) -> Result<Eid, GraphError> {
        let trimmed = alias_title.trim();
        self.validate_new_page_title(trimmed, false)?;
        let alias_eid = self.transact(|g| {
            let ae = g.page_checked(trimmed)?;
            g.add_page_alias_eid(page, ae)?;
            Ok::<Eid, GraphError>(ae)
        })?;
        Ok(alias_eid)
    }

    /// Registers `alias_eid` as an alias of `page` via `PROP_ALIAS`.
    pub fn add_page_alias_eid(&mut self, page: Eid, alias_eid: Eid) -> Result<(), GraphError> {
        self.validate_alias_pair(page, alias_eid)?;
        self.transact(|g| {
            g.edit(alias_eid, |n| n.auto_created = false);
            g.edit(page, |n| {
                let mut items = n
                    .prop(builtin::PROP_ALIAS)
                    .map_or_else(Vec::new, |v| match v {
                        Value::Many(vs) => vs.clone(),
                        other => vec![other.clone()],
                    });
                let entry = Value::Ref(alias_eid);
                if !items.contains(&entry) {
                    items.push(entry);
                }
                set_prop(&mut n.props, builtin::PROP_ALIAS, Some(Value::Many(items)));
            });
            g.rebuild_refs(page);
        });
        Ok(())
    }

    pub fn remove_page_alias(&mut self, page: Eid, alias_eid: Eid) -> bool {
        let Some(node) = self.node(page) else { return false };
        let Some(existing) = node.prop(builtin::PROP_ALIAS) else { return false };
        let mut items: Vec<Value> = match existing {
            Value::Many(vs) => vs.clone(),
            other => vec![other.clone()],
        };
        let before = items.len();
        items.retain(|v| *v != Value::Ref(alias_eid));
        if items.len() == before {
            return false;
        }
        let next = (!items.is_empty()).then_some(Value::Many(items));
        self.transact(|g| {
            let changed = g.edit(page, |n| set_prop(&mut n.props, builtin::PROP_ALIAS, next));
            g.rebuild_refs(page);
            changed
        })
    }

    fn alias_owner(&self, page: Eid) -> Option<Eid> {
        self.referrers(page).iter().copied().find(|&r| {
            r != page
                && self
                    .node(r)
                    .and_then(|n| n.prop(builtin::PROP_ALIAS))
                    .is_some_and(|v| v.ref_targets().contains(&page))
        })
    }

    /// Returns all peer pages in `page`'s alias group (works symmetrically whether called on the
    /// canonical owner page or any alias target).
    pub fn aliases_of(&self, page: Eid) -> Vec<Eid> {
        let mut group = BTreeSet::new();
        if let Some(owned) = self.node(page).and_then(|n| n.prop(builtin::PROP_ALIAS)) {
            group.extend(owned.ref_targets());
        }
        if let Some(owner) = self.alias_owner(page) {
            group.insert(owner);
            if let Some(owned) = self.node(owner).and_then(|n| n.prop(builtin::PROP_ALIAS)) {
                group.extend(owned.ref_targets());
            }
        }
        group.remove(&page);
        group.into_iter().collect()
    }

    /// Returns `[page]` followed by all its symmetric alias peers.
    pub(crate) fn alias_set(&self, page: Eid) -> Vec<Eid> {
        let mut out = vec![page];
        for peer in self.aliases_of(page) {
            if !out.contains(&peer) {
                out.push(peer);
            }
        }
        out
    }

    // ---- a/b/c namespaces (page.cljs:318-381) ----------------------------------------------

    /// Ensures parent hierarchy pages or parent classes exist for slash-separated titles (`a/b/c`).
    pub(crate) fn ensure_namespace_parents(&mut self, eid: Eid, title: &str, is_tag: bool) {
        if !title.contains('/') || self.node(eid).is_some_and(|n| n.journal_day.is_some()) {
            return;
        }
        let parts: Vec<&str> = title.split('/').map(str::trim).filter(|s| !s.is_empty()).collect();
        if parts.len() < 2 {
            return;
        }
        let mut prefix = String::new();
        let mut prev_eid: Option<Eid> = None;
        for (idx, part) in parts.iter().enumerate() {
            if idx > 0 {
                prefix.push('/');
            }
            prefix.push_str(part);
            let cur_eid = if idx + 1 == parts.len() {
                eid
            } else if let Some(existing) = self.page_by_name(&prefix) {
                existing
            } else {
                let ne = self.alloc();
                let mut n = self.blank(&prefix, Some(prefix.to_lowercase()), None, None, String::new());
                n.tags = vec![if is_tag { builtin::CLASS_TAG } else { builtin::CLASS_PAGE }];
                self.put(ne, Some(n));
                ne
            };
            if let Some(parent_eid) = prev_eid
                && cur_eid != parent_eid
                && cur_eid >= builtin::FIRST_USER
            {
                if is_tag {
                    self.edit(parent_eid, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
                    self.edit(cur_eid, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
                    let _ = self.add_class_extends(cur_eid, parent_eid);
                } else {
                    self.edit(cur_eid, |n| {
                        if n.parent != Some(parent_eid) {
                            n.parent = Some(parent_eid);
                        }
                    });
                }
            }
            prev_eid = Some(cur_eid);
        }
    }

    pub fn namespace_children(&self, page: Eid) -> Vec<Eid> {
        self.ns_children.get(&page).cloned().unwrap_or_default()
    }

    pub fn namespace_descendants(&self, page: Eid) -> Vec<Eid> {
        let mut out = Vec::new();
        let mut stack = vec![page];
        while let Some(cur) = stack.pop() {
            for child in self.namespace_children(cur) {
                if child != page && !out.contains(&child) {
                    out.push(child);
                    stack.push(child);
                }
            }
        }
        out
    }
}
