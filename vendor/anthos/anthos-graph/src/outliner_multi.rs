//! Multi-block outliner operations matching Logseq semantics
//! (`deps/outliner/src/logseq/outliner/core.cljs:83-96,1043-1709`, `op.cljs:86-93`).
//! Every public mutating operation executes in a single undo transaction.

use std::collections::{HashMap, HashSet};

use crate::graph::Graph;
use crate::model::{builtin, Eid, Node, Value};
use crate::outliner::add_unique;
use crate::parse::{format_uuid, tokens, Token};

/// Recursive specification of a block subtree for tree copy/paste and template instantiation.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockSpec {
    pub title: String,
    pub props: Vec<(String, Value)>,
    pub tags: Vec<Eid>,
    pub collapsed: bool,
    pub children: Vec<BlockSpec>,
    pub source_uuid: Option<u128>,
}

impl BlockSpec {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            props: Vec::new(),
            tags: Vec::new(),
            collapsed: false,
            children: Vec::new(),
            source_uuid: None,
        }
    }

    pub fn with_children(mut self, children: Vec<BlockSpec>) -> Self {
        self.children = children;
        self
    }
}

fn is_internal_recycle_prop(prop_eid: Eid) -> bool {
    matches!(
        prop_eid,
        builtin::PROP_DELETED_AT
            | builtin::PROP_RECYCLE_ORIG_PARENT
            | builtin::PROP_RECYCLE_ORIG_PAGE
            | builtin::PROP_RECYCLE_ORIG_ORDER
            | builtin::PROP_USED_TEMPLATE
    )
}

fn remap_block_uuids(text: &str, map: &HashMap<u128, u128>) -> String {
    if map.is_empty() || !text.contains("((") {
        return text.to_string();
    }
    let mut toks: Vec<_> = tokens(text)
        .into_iter()
        .filter_map(|(span, tok)| match tok {
            Token::Block(u) => map.get(&u).map(|&nu| (span, nu)),
            _ => None,
        })
        .collect();
    if toks.is_empty() {
        return text.to_string();
    }
    toks.sort_by_key(|(s, _)| s.start);
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for (span, new_u) in toks {
        if span.start < last {
            continue;
        }
        out.push_str(&text[last..span.start]);
        out.push_str("((");
        out.push_str(&format_uuid(new_u));
        out.push_str("))");
        last = span.end;
    }
    out.push_str(&text[last..]);
    out
}

impl Graph {
    /// Drops non-existent, page, and recycled entities, deduplicates, and strips blocks whose
    /// ancestor is also present (`core.cljs:83-96`).
    pub fn top_level_selection(&self, selection: &[Eid]) -> Vec<Eid> {
        let mut set = HashSet::new();
        let mut unique = Vec::new();
        for &e in selection {
            if e >= builtin::FIRST_USER
                && !self.is_recycled(e)
                && self.node(e).is_some_and(|n| !n.is_page())
                && set.insert(e)
            {
                unique.push(e);
            }
        }
        unique
            .into_iter()
            .filter(|&e| {
                let mut cur = self.node(e).and_then(|n| n.parent);
                for _ in 0..self.nodes.len() {
                    let Some(p) = cur else { break };
                    if set.contains(&p) {
                        return false;
                    }
                    cur = self.node(p).and_then(|n| n.parent);
                }
                true
            })
            .collect()
    }

    /// Returns `(common_parent, ordered_eids)` iff top-level selected blocks are consecutive
    /// siblings under the same parent (`core.cljs:1239-1257,1592-1594`).
    pub fn consecutive_siblings(&self, selection: &[Eid]) -> Option<(Eid, Vec<Eid>)> {
        let top = self.top_level_selection(selection);
        let first = *top.first()?;
        let parent = self.node(first)?.parent?;
        let sibs = self.children(parent);
        let mut indexed: Vec<(usize, Eid)> = Vec::with_capacity(top.len());
        for e in top {
            if self.node(e)?.parent != Some(parent) {
                return None;
            }
            let pos = sibs.iter().position(|&s| s == e)?;
            indexed.push((pos, e));
        }
        indexed.sort_by_key(|&(pos, _)| pos);
        if indexed.windows(2).any(|w| w[1].0 != w[0].0 + 1) {
            return None;
        }
        Some((parent, indexed.into_iter().map(|(_, e)| e).collect()))
    }

    /// Normalizes top-level selected blocks to page pre-order document order (`core.cljs:1239-1257`).
    pub fn document_order_selection(&self, selection: &[Eid]) -> Vec<Eid> {
        let top = self.top_level_selection(selection);
        if top.len() <= 1 {
            return top;
        }
        let wanted: HashSet<Eid> = top.iter().copied().collect();
        let mut ordered = Vec::with_capacity(top.len());
        let mut seen_pages = HashSet::new();
        for &e in &top {
            let Some(page) = self.page_of(e) else { continue };
            if !seen_pages.insert(page) {
                continue;
            }
            for (cand, _) in self.outline(page, true) {
                if wanted.contains(&cand) {
                    ordered.push(cand);
                }
            }
        }
        ordered
    }

    /// Captures a reusable [`BlockSpec`] tree (titles, properties, tags, UUIDs) for `selection`.
    pub fn extract_block_tree(&self, selection: &[Eid]) -> Vec<BlockSpec> {
        self.top_level_selection(selection)
            .into_iter()
            .filter_map(|e| self.extract_single_spec(e))
            .collect()
    }

    pub(crate) fn extract_single_spec(&self, eid: Eid) -> Option<BlockSpec> {
        let n = self.node(eid)?;
        if n.is_page() {
            return None;
        }
        let props = n
            .props
            .iter()
            .filter(|(k, _)| !is_internal_recycle_prop(*k))
            .filter_map(|(k, v)| self.node(*k).map(|kn| (kn.title.clone(), v.clone())))
            .collect();
        let children = self
            .children(eid)
            .iter()
            .filter_map(|&c| self.extract_single_spec(c))
            .collect();
        Some(BlockSpec {
            title: n.title.clone(),
            props,
            tags: n.tags.clone(),
            collapsed: n.collapsed,
            children,
            source_uuid: Some(n.uuid),
        })
    }

    /// Inserts a forest of [`BlockSpec`] nodes at `target`, reminting fresh UUIDs while remapping
    /// internal `((uuid))` references inside the inserted tree (`core.cljs:1043-1193`).
    pub fn insert_block_tree(&mut self, target: Eid, sibling: bool, nodes: &[BlockSpec]) -> Vec<Eid> {
        if nodes.is_empty() || self.is_recycled(target) || self.page_of(target).is_none() {
            return Vec::new();
        }
        let (parent, init_prev) = if sibling {
            let Some(p) = self.node(target).filter(|n| !n.is_page()).and_then(|n| n.parent) else {
                return Vec::new();
            };
            (p, Some(target))
        } else {
            (target, None)
        };
        let mut uuid_map = HashMap::new();
        let mut pre_uuids = Vec::new();
        self.alloc_spec_uuids(nodes, &mut uuid_map, &mut pre_uuids);
        self.transact(|g| {
            let mut cursor = 0usize;
            g.insert_specs_under(parent, init_prev, nodes, &uuid_map, &pre_uuids, &mut cursor)
        })
    }

    fn alloc_spec_uuids(
        &mut self,
        specs: &[BlockSpec],
        map: &mut HashMap<u128, u128>,
        out: &mut Vec<u128>,
    ) {
        for spec in specs {
            let nu = self.new_uuid();
            if let Some(old) = spec.source_uuid {
                map.insert(old, nu);
            }
            out.push(nu);
            self.alloc_spec_uuids(&spec.children, map, out);
        }
    }

    fn insert_specs_under(
        &mut self,
        parent: Eid,
        mut prev: Option<Eid>,
        specs: &[BlockSpec],
        uuid_map: &HashMap<u128, u128>,
        pre_uuids: &[u128],
        cursor: &mut usize,
    ) -> Vec<Eid> {
        let Some(page) = self.page_of(parent) else {
            return Vec::new();
        };
        let mut roots = Vec::with_capacity(specs.len());
        for spec in specs {
            let nu = pre_uuids[*cursor];
            *cursor += 1;
            let order = self.order_after(parent, prev, None);
            let eid = self.alloc();
            let mut n = self.blank("", None, Some(parent), Some(page), order);
            n.uuid = nu;
            n.collapsed = spec.collapsed;
            self.put(eid, Some(n));
            let title = remap_block_uuids(&spec.title, uuid_map);
            self.apply_content(eid, &title);
            for &t in &spec.tags {
                if self.node(t).is_some() {
                    self.edit(eid, |n| add_unique(&mut n.tags, t));
                }
            }
            for (k, v) in &spec.props {
                let _ = self.set_property_checked(eid, k, Some(v.clone()));
            }
            self.rebuild_refs(eid);
            self.insert_specs_under(eid, None, &spec.children, uuid_map, pre_uuids, cursor);
            prev = Some(eid);
            roots.push(eid);
        }
        roots
    }

    /// Indents consecutive sibling blocks under their shared left sibling (`core.cljs:1586-1625`).
    pub fn indent_blocks(&mut self, selection: &[Eid]) -> bool {
        let Some((_, ordered)) = self.consecutive_siblings(selection) else {
            return false;
        };
        let Some(left) = self.sibling(ordered[0], -1) else {
            return false;
        };
        self.transact(|g| {
            g.edit(left, |n| n.collapsed = false);
            let mut prev = g.children(left).last().copied();
            for b in ordered {
                g.move_to(b, left, prev);
                prev = Some(b);
            }
            true
        })
    }

    /// Outdents consecutive sibling blocks to their grandparent (`core.cljs:1627-1650`).
    /// When `!logical`, trailing right siblings of the last selected block move under it.
    pub fn outdent_blocks(&mut self, selection: &[Eid], logical: bool) -> bool {
        let Some((parent, ordered)) = self.consecutive_siblings(selection) else {
            return false;
        };
        let Some(grand) = self.node(parent).filter(|p| !p.is_page()).and_then(|p| p.parent) else {
            return false;
        };
        let last_sel = *ordered.last().expect("non-empty selection");
        let sibs = self.children(parent);
        let right: Vec<Eid> = sibs.iter().skip_while(|&&s| s != last_sel).skip(1).copied().collect();
        self.transact(|g| {
            let mut after = parent;
            for &b in &ordered {
                if !g.move_to(b, grand, Some(after)) {
                    return false;
                }
                after = b;
            }
            if !logical && !right.is_empty() {
                let mut prev_child = g.children(last_sel).last().copied();
                for r in right {
                    g.move_to(r, last_sel, prev_child);
                    prev_child = Some(r);
                }
            }
            true
        })
    }

    /// Moves selected blocks under `parent` after `prev` in document order (`core.cljs:1455-1519`).
    pub fn move_blocks(&mut self, selection: &[Eid], parent: Eid, prev: Option<Eid>) -> bool {
        let ordered = self.document_order_selection(selection);
        if ordered.is_empty()
            || self.is_recycled(parent)
            || self.page_of(parent).is_none()
            || ordered.iter().any(|&b| b == parent || self.is_ancestor(b, parent) || Some(b) == prev)
        {
            return false;
        }
        self.transact(|g| {
            let mut cursor = prev;
            for b in ordered {
                if !g.move_to(b, parent, cursor) {
                    return false;
                }
                cursor = Some(b);
            }
            true
        })
    }

    pub fn move_blocks_up(&mut self, selection: &[Eid]) -> bool {
        let Some((parent, ordered)) = self.consecutive_siblings(selection) else {
            return false;
        };
        if let Some(left) = self.sibling(ordered[0], -1) {
            return self.move_blocks(&ordered, parent, self.sibling(left, -1));
        }
        let Some(uncle) = self
            .sibling(parent, -1)
            .filter(|_| !self.node(parent).is_some_and(Node::is_page))
        else {
            return false;
        };
        let last = self.children(uncle).last().copied();
        self.move_blocks(&ordered, uncle, last)
    }

    pub fn move_blocks_down(&mut self, selection: &[Eid]) -> bool {
        let Some((parent, ordered)) = self.consecutive_siblings(selection) else {
            return false;
        };
        let last_sel = *ordered.last().expect("non-empty selection");
        if let Some(right) = self.sibling(last_sel, 1) {
            return self.move_blocks(&ordered, parent, Some(right));
        }
        let Some(uncle) = self
            .sibling(parent, 1)
            .filter(|_| !self.node(parent).is_some_and(Node::is_page))
        else {
            return false;
        };
        self.move_blocks(&ordered, uncle, None)
    }
}
