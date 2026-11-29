//! Write operations with Logseq's outliner semantics (`deps/outliner/src/logseq/outliner/core.cljs`):
//! - **indent**: become the last child of the left sibling (expanding it if collapsed);
//! - **outdent** (default "direct" mode): move after the parent, and the right siblings become
//!   the outdented block's last children; "logical" mode just moves the block;
//! - **move up/down**: swap with the neighbour, hopping into the parent's neighbour at the edges;
//! - **delete**: removes the whole subtree and strips links that pointed at it.
//!
//! Every public method is one undo step.

use crate::graph::Graph;
use crate::model::{builtin, Eid, Node, Value};
use crate::parse::{self, Token};
use crate::validate::GraphError;

pub(crate) fn add_unique(list: &mut Vec<Eid>, e: Eid) {
    if !list.contains(&e) {
        list.push(e);
    }
}

pub(crate) fn set_prop(props: &mut Vec<(Eid, Value)>, key: Eid, value: Option<Value>) {
    match (props.iter().position(|(k, _)| *k == key), value) {
        (Some(i), Some(v)) => props[i].1 = v,
        (None, Some(v)) => props.push((key, v)),
        (Some(i), None) => {
            props.remove(i);
        }
        (None, None) => {}
    }
}

fn strip_ref_from_props(props: &mut Vec<(Eid, Value)>, dead: Eid) {
    props.retain_mut(|(_, v)| match v {
        Value::Ref(e) => *e != dead,
        Value::Many(items) => {
            items.retain(|item| *item != Value::Ref(dead));
            !items.is_empty()
        }
        _ => true,
    });
}

impl Graph {
    // ---- pages -------------------------------------------------------------------------------

    /// Gets or creates a validated user page titled `title` (names are case-insensitive).
    pub fn page_checked(&mut self, title: &str) -> Result<Eid, GraphError> {
        self.create_page_raw(title, false, false)
    }

    pub(crate) fn create_page_raw(
        &mut self,
        title: &str,
        allow_journal: bool,
        auto_created: bool,
    ) -> Result<Eid, GraphError> {
        let trimmed = title.trim();
        if let Some(e) = self.page_by_name(trimmed) {
            if !auto_created && self.node(e).is_some_and(|n| n.auto_created) {
                self.transact(|g| {
                    g.edit(e, |n| n.auto_created = false);
                });
            }
            return Ok(e);
        }
        self.validate_new_page_title(trimmed, allow_journal)?;
        Ok(self.transact(|g| {
            let eid = g.alloc();
            let mut n = g.blank(trimmed, Some(trimmed.to_lowercase()), None, None, String::new());
            n.auto_created = auto_created;
            n.tags = vec![builtin::CLASS_PAGE];
            g.put(eid, Some(n));
            if !allow_journal && trimmed.contains('/') {
                g.ensure_namespace_parents(eid, trimmed, false);
            }
            eid
        }))
    }

    /// Gets or creates the page titled `title` (names are case-insensitive).
    pub fn page(&mut self, title: &str) -> Option<Eid> {
        self.page_checked(title).ok()
    }

    /// Gets or creates the journal page for `day` (`yyyymmdd`).
    pub fn journal(&mut self, day: u32) -> Eid {
        if let Some(e) = self.journal_by_day(day) {
            return e;
        }
        let title = parse::journal_title(day);
        self.transact(|g| {
            let eid = g.create_page_raw(&title, true, false).expect("journal title is valid");
            g.edit(eid, |n| {
                n.uuid = crate::uuid_det::journal_uuid(day);
                n.journal_day = Some(day);
                n.tags.retain(|t| *t != builtin::CLASS_PAGE);
                add_unique(&mut n.tags, builtin::CLASS_JOURNAL);
            });
            g.rebuild_date_refs_for_day(day);
            eid
        })
    }

    /// Gets or creates today's journal page in the local OS timezone.
    pub fn today_journal(&mut self) -> Eid {
        self.journal(parse::today_local_journal_day())
    }

    /// Renames a user page. Because block content stores stable `[[uuid]]` / `#[[uuid]]`
    /// references, only the page node itself is modified; display text updates on read.
    /// Returns `false` if validation fails (see [`Graph::rename_page_checked`]).
    pub fn rename_page(&mut self, page: Eid, new_title: &str) -> bool {
        self.rename_page_checked(page, new_title).unwrap_or(false)
    }

    /// Deletes a user page, its blocks, and links pointing at any of them.
    pub fn delete_page(&mut self, page: Eid) -> bool {
        if page < builtin::FIRST_USER || !self.node(page).is_some_and(Node::is_page) {
            return false;
        }
        self.transact(|g| g.remove_subtree(page));
        true
    }

    // ---- blocks ------------------------------------------------------------------------------

    /// Adds a block as the last child of `parent` (a page or a block).
    pub fn append_block(&mut self, parent: Eid, text: &str) -> Option<Eid> {
        let prev = self.children(parent).last().copied();
        self.create_block(parent, prev, text)
    }

    /// Logseq's insert: right after `target` when `sibling`, otherwise as its first child.
    pub fn insert_block(&mut self, target: Eid, sibling: bool, text: &str) -> Option<Eid> {
        if sibling {
            let parent = self.node(target)?.parent?;
            self.create_block(parent, Some(target), text)
        } else {
            self.create_block(target, None, text)
        }
    }

    pub(crate) fn create_block(&mut self, parent: Eid, prev: Option<Eid>, text: &str) -> Option<Eid> {
        let page = self.page_of(parent)?;
        Some(self.transact(|g| {
            let order = g.order_after(parent, prev, None);
            let eid = g.alloc();
            let n = g.blank("", None, Some(parent), Some(page), order);
            g.put(eid, Some(n));
            g.apply_content(eid, text);
            eid
        }))
    }

    /// Saves edited block text: re-parses refs/tags, and converts a leading marker or `[#A]`
    /// into the status/priority properties (removing them from the text, as DB graphs do).
    pub fn save_block(&mut self, eid: Eid, text: &str) -> bool {
        if eid < builtin::FIRST_USER || self.node(eid).is_none_or(Node::is_page) {
            return false;
        }
        self.transact(|g| g.apply_content(eid, text))
    }

    pub(crate) fn apply_content(&mut self, eid: Eid, text: &str) -> bool {
        let parsed = parse::parse_block(text);
        let old_targets = self.node(eid).map_or_else(Vec::new, Node::link_targets);
        let old_inline: Vec<Eid> = self.node(eid).map_or_else(Vec::new, |n| {
            parse::tokens(&n.title)
                .into_iter()
                .filter_map(|(_, t)| match t {
                    Token::Tag(ref s) => parse::parse_uuid(s.trim())
                        .and_then(|u| self.by_uuid(u))
                        .or_else(|| self.page_by_name(s)),
                    _ => None,
                })
                .collect()
        });
        let encoded = self.encode_id_refs(&parsed.title);
        let mut tags = Vec::new();
        for (_, tok) in parse::tokens(&encoded) {
            if let Token::Tag(name) = tok {
                let target = parse::parse_uuid(name.trim())
                    .and_then(|u| self.by_uuid(u))
                    .or_else(|| self.page_auto(&name));
                if let Some(p) = target {
                    self.edit(p, |n| add_unique(&mut n.tags, builtin::CLASS_TAG));
                    let resolved_title = self.node(p).map(|pn| pn.title.clone()).unwrap_or(name);
                    if resolved_title.contains('/') {
                        self.ensure_namespace_parents(p, &resolved_title, true);
                    }
                    tags.push(p);
                }
            }
        }
        let changed = self.edit(eid, |n| {
            n.title = encoded;
            n.tags.retain(|t| !old_inline.contains(t));
            for t in tags {
                add_unique(&mut n.tags, t);
            }
        });
        let status = parsed.status.is_some_and(|s| self.status_inner(eid, Some(s)));
        let priority = parsed.priority.is_some_and(|p| self.priority_inner(eid, Some(p)));
        self.rebuild_refs(eid);
        for target in old_targets {
            self.gc_orphan_page(target);
        }
        changed || status || priority
    }

    /// Deletes a block and its children.
    pub fn delete_block(&mut self, eid: Eid) -> bool {
        if eid < builtin::FIRST_USER || self.node(eid).is_none_or(Node::is_page) {
            return false;
        }
        self.transact(|g| g.remove_subtree(eid));
        true
    }

    pub(crate) fn remove_subtree(&mut self, eid: Eid) {
        if self.node(eid).is_some_and(Node::is_page) {
            for sub in self.namespace_children(eid) {
                self.edit(sub, |n| n.parent = None);
            }
        }
        for c in self.children(eid).to_vec() {
            self.remove_subtree(c);
        }
        let old_targets = self.node(eid).map_or_else(Vec::new, Node::link_targets);
        self.put(eid, None);
        for r in self.referrers(eid).to_vec() {
            self.edit(r, |n| {
                n.refs.retain(|&x| x != eid);
                n.tags.retain(|&x| x != eid);
                if n.link == Some(eid) {
                    n.link = None;
                }
                strip_ref_from_props(&mut n.props, eid);
            });
        }
        for target in old_targets {
            self.gc_orphan_page(target);
        }
    }

    /// Retracts a page if it was only auto-created by an inline `[[ref]]` / `#tag` and now has
    /// zero incoming references, zero child blocks, zero namespace subpages, and zero custom
    /// properties (matching Logseq's `remove-orphaned-page-refs!`).
    pub(crate) fn gc_orphan_page(&mut self, page: Eid) {
        if page < builtin::FIRST_USER
            || !self.referrers(page).is_empty()
            || !self.children(page).is_empty()
            || !self.namespace_children(page).is_empty()
        {
            return;
        }
        let is_orphan = self.node(page).is_some_and(|n| {
            n.is_page()
                && n.auto_created
                && n.journal_day.is_none()
                && n.props.is_empty()
                && !n.tags.contains(&builtin::CLASS_WHITEBOARD)
                && !n.tags.contains(&builtin::CLASS_PROPERTY)
        });
        if is_orphan {
            self.put(page, None);
        }
    }

    pub fn set_collapsed(&mut self, eid: Eid, collapsed: bool) -> bool {
        self.transact(|g| g.edit(eid, |n| n.collapsed = collapsed))
    }

    // ---- structure ---------------------------------------------------------------------------

    pub(crate) fn sibling(&self, eid: Eid, offset: isize) -> Option<Eid> {
        let parent = self.node(eid)?.parent?;
        let sibs = self.children(parent);
        let i = sibs.iter().position(|&s| s == eid)?.checked_add_signed(offset)?;
        sibs.get(i).copied()
    }

    pub(crate) fn is_ancestor(&self, ancestor: Eid, mut eid: Eid) -> bool {
        for _ in 0..self.nodes.len() {
            match self.node(eid).and_then(|n| n.parent) {
                Some(p) if p == ancestor => return true,
                Some(p) => eid = p,
                None => return false,
            }
        }
        false
    }

    /// Moves `eid` (with its subtree) under `parent`, right after `prev` (first when `None`).
    pub fn move_block(&mut self, eid: Eid, parent: Eid, prev: Option<Eid>) -> bool {
        self.transact(|g| g.move_to(eid, parent, prev))
    }

    pub(crate) fn move_to(&mut self, eid: Eid, parent: Eid, prev: Option<Eid>) -> bool {
        if eid == parent || self.is_ancestor(eid, parent) || self.node(eid).is_none_or(Node::is_page) {
            return false;
        }
        let Some(page) = self.page_of(parent) else { return false };
        let order = self.order_after(parent, prev, Some(eid));
        let old_page = self.node(eid).and_then(|n| n.page);
        let moved = self.edit(eid, |n| {
            n.parent = Some(parent);
            n.page = Some(page);
            n.order = order;
        });
        if old_page != Some(page) {
            for (d, _) in self.outline(eid, true).into_iter().skip(1) {
                self.edit(d, |n| n.page = Some(page));
            }
        }
        moved
    }

    pub fn indent(&mut self, eid: Eid) -> bool {
        let Some(left) = self.sibling(eid, -1) else { return false };
        self.transact(|g| {
            g.edit(left, |n| n.collapsed = false);
            let last = g.children(left).last().copied();
            g.move_to(eid, left, last)
        })
    }

    /// `logical == false` is Logseq's default: right siblings follow as children.
    pub fn outdent(&mut self, eid: Eid, logical: bool) -> bool {
        let Some(parent) = self.node(eid).and_then(|n| n.parent) else { return false };
        let Some(grand) = self.node(parent).filter(|p| !p.is_page()).and_then(|p| p.parent) else {
            return false;
        };
        let sibs = self.children(parent);
        let right: Vec<Eid> = sibs.iter().skip_while(|&&s| s != eid).skip(1).copied().collect();
        self.transact(|g| {
            let moved = g.move_to(eid, grand, Some(parent));
            if moved && !logical {
                for r in right {
                    let last = g.children(eid).last().copied();
                    g.move_to(r, eid, last);
                }
            }
            moved
        })
    }

    pub fn move_up(&mut self, eid: Eid) -> bool {
        let Some(parent) = self.node(eid).and_then(|n| n.parent) else { return false };
        self.transact(|g| match g.sibling(eid, -1) {
            Some(left) => {
                let before_left = g.sibling(left, -1);
                g.move_to(eid, parent, before_left)
            }
            None => match g.sibling(parent, -1).filter(|_| !g.node(parent).is_some_and(Node::is_page)) {
                Some(uncle) => {
                    let last = g.children(uncle).last().copied();
                    g.move_to(eid, uncle, last)
                }
                None => false,
            },
        })
    }

    pub fn move_down(&mut self, eid: Eid) -> bool {
        let Some(parent) = self.node(eid).and_then(|n| n.parent) else { return false };
        self.transact(|g| match g.sibling(eid, 1) {
            Some(right) => g.move_to(eid, parent, Some(right)),
            None => match g.sibling(parent, 1).filter(|_| !g.node(parent).is_some_and(Node::is_page)) {
                Some(uncle) => g.move_to(eid, uncle, None),
                None => false,
            },
        })
    }
}
