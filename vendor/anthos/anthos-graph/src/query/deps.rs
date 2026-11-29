//! Query watch-key extraction and delta invalidation keys
//! (`src/main/frontend/worker/render_affected_keys.cljs:330-385,545-582`).

use std::collections::BTreeSet;

use crate::graph::{Graph, GraphDelta};
use crate::model::{builtin, Eid, Node, Value};

use super::ast::{BuiltinTsProp, Query, RefSpec};
use super::eval::QueryCtx;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WatchKey {
    AllBlocks,
    Tasks,
    Prop(Eid),
    Tag(Eid),
    ClassTree,
    Ref(Eid),
    PageBlocks(Eid),
    Journals,
    UnresolvedName(String),
}

pub fn watch_keys(g: &Graph, q: &Query, ctx: QueryCtx) -> BTreeSet<WatchKey> {
    let mut keys = BTreeSet::new();
    collect_watch_keys(g, q, ctx, &mut keys);
    keys
}

fn collect_watch_keys(g: &Graph, q: &Query, ctx: QueryCtx, out: &mut BTreeSet<WatchKey>) {
    match q {
        Query::And(qs) | Query::Or(qs) => {
            if qs.is_empty() {
                out.insert(WatchKey::AllBlocks);
            } else {
                for c in qs {
                    collect_watch_keys(g, c, ctx, out);
                }
            }
        }
        Query::Not(inner) => {
            out.insert(WatchKey::AllBlocks);
            collect_watch_keys(g, inner, ctx, out);
        }
        Query::Task(_) => {
            out.insert(WatchKey::Tasks);
            out.insert(WatchKey::ClassTree);
        }
        Query::Priority(_) => {
            out.insert(WatchKey::Prop(builtin::PROP_PRIORITY));
            out.insert(WatchKey::ClassTree);
        }
        Query::Page(spec) => {
            if let Some(p) = g.resolve_ref_spec(spec, ctx) {
                out.insert(WatchKey::PageBlocks(p));
            } else if let RefSpec::Name(name) = spec {
                out.insert(WatchKey::UnresolvedName(name.trim().to_lowercase()));
            }
        }
        Query::Ref(spec) => {
            if let Some(t) = g.resolve_ref_spec(spec, ctx) {
                for peer in g.alias_set(t) {
                    out.insert(WatchKey::Ref(peer));
                }
                out.insert(WatchKey::PageBlocks(t));
            } else if let RefSpec::Name(name) = spec {
                out.insert(WatchKey::UnresolvedName(name.trim().to_lowercase()));
            }
        }
        Query::Tag(tag) => {
            if let Some(t) = g.page_by_name(tag) {
                out.insert(WatchKey::Tag(t));
                for desc in g.class_descendants(t) {
                    out.insert(WatchKey::Tag(desc));
                }
                out.insert(WatchKey::ClassTree);
            } else {
                out.insert(WatchKey::UnresolvedName(tag.trim().to_lowercase()));
            }
        }
        Query::PageTags(tags) => {
            out.insert(WatchKey::ClassTree);
            for t in tags {
                if let Some(p) = g.page_by_name(t) {
                    out.insert(WatchKey::Tag(p));
                } else {
                    out.insert(WatchKey::UnresolvedName(t.trim().to_lowercase()));
                }
            }
        }
        Query::AllPageTags => {
            out.insert(WatchKey::ClassTree);
        }
        Query::Property { key, case_exact, .. } => {
            if let Some(p) = g.resolve_prop_key(key, *case_exact) {
                out.insert(WatchKey::Prop(p));
                out.insert(WatchKey::ClassTree);
            } else {
                out.insert(WatchKey::UnresolvedName(key.trim().to_lowercase()));
            }
        }
        Query::BetweenJournal { .. } => {
            out.insert(WatchKey::Journals);
        }
        Query::BetweenProp { prop, builtin_ts, .. } => {
            match builtin_ts {
                Some(BuiltinTsProp::CreatedAt | BuiltinTsProp::UpdatedAt) => {
                    out.insert(WatchKey::AllBlocks);
                }
                None => {
                    if let Some(p) = g.page_by_name(prop) {
                        out.insert(WatchKey::Prop(p));
                    } else {
                        out.insert(WatchKey::UnresolvedName(prop.trim().to_lowercase()));
                    }
                }
            }
        }
        Query::Sample(_) => {}
        Query::SortBy { key, .. } => {
            if let Some(p) = g.page_by_name(key) {
                out.insert(WatchKey::Prop(p));
            }
        }
        Query::AllBlocks | Query::Text(_) => {
            out.insert(WatchKey::AllBlocks);
        }
    }
}

/// Computes the minimal set of [`WatchKey`]s invalidated by `delta` (`render_affected_keys.cljs:545`).
pub fn affected_keys(g: &Graph, delta: &GraphDelta) -> BTreeSet<WatchKey> {
    let mut dirty = BTreeSet::new();
    for (eid, before, after) in delta {
        record_node_diff(g, *eid, before.as_ref(), after.as_ref(), &mut dirty);
    }
    dirty
}

fn record_node_diff(
    g: &Graph,
    eid: Eid,
    before: Option<&Node>,
    after: Option<&Node>,
    dirty: &mut BTreeSet<WatchKey>,
) {
    match (before, after) {
        (Some(b), Some(a)) if b == a => {}
        (Some(b), Some(a)) => {
            dirty.insert(WatchKey::AllBlocks);
            if b.name != a.name {
                if let Some(name) = &b.name {
                    dirty.insert(WatchKey::UnresolvedName(name.clone()));
                }
                if let Some(name) = &a.name {
                    dirty.insert(WatchKey::UnresolvedName(name.clone()));
                }
                dirty.insert(WatchKey::Ref(eid));
            }
            if b.page != a.page || b.parent != a.parent {
                for pg in [b.page, a.page].into_iter().flatten() {
                    dirty.insert(WatchKey::PageBlocks(pg));
                    if g.node(pg).is_some_and(|pn| pn.journal_day.is_some()) {
                        dirty.insert(WatchKey::Journals);
                    }
                }
            }
            if b.journal_day.is_some() || a.journal_day.is_some() {
                dirty.insert(WatchKey::Journals);
            }
            if b.tags != a.tags {
                for t in b.tags.iter().chain(&a.tags).copied() {
                    if !b.tags.contains(&t) || !a.tags.contains(&t) {
                        if t == builtin::CLASS_TASK || g.class_ancestors(t).contains(&builtin::CLASS_TASK) {
                            dirty.insert(WatchKey::Tasks);
                        }
                        for anc in g.class_ancestors(t) {
                            dirty.insert(WatchKey::Tag(anc));
                        }
                        if t == builtin::CLASS_TAG {
                            dirty.insert(WatchKey::ClassTree);
                        }
                    }
                }
            }
            diff_props(g, eid, &b.props, &a.props, dirty);
            diff_refs(g, b, a, dirty);
        }
        (None, Some(n)) | (Some(n), None) => {
            dirty.insert(WatchKey::AllBlocks);
            if let Some(name) = &n.name {
                dirty.insert(WatchKey::UnresolvedName(name.clone()));
            }
            if let Some(pg) = n.page {
                dirty.insert(WatchKey::PageBlocks(pg));
                if g.node(pg).is_some_and(|pn| pn.journal_day.is_some()) {
                    dirty.insert(WatchKey::Journals);
                }
            }
            if n.journal_day.is_some() {
                dirty.insert(WatchKey::Journals);
            }
            for &t in &n.tags {
                if t == builtin::CLASS_TASK || g.class_ancestors(t).contains(&builtin::CLASS_TASK) {
                    dirty.insert(WatchKey::Tasks);
                }
                for anc in g.class_ancestors(t) {
                    dirty.insert(WatchKey::Tag(anc));
                }
                if t == builtin::CLASS_TAG {
                    dirty.insert(WatchKey::ClassTree);
                }
            }
            for (k, _) in &n.props {
                mark_prop_dirty(*k, eid, dirty);
            }
            for t in n.link_targets() {
                for peer in g.alias_set(t) {
                    dirty.insert(WatchKey::Ref(peer));
                }
            }
        }
        (None, None) => {}
    }
}

fn diff_props(
    g: &Graph,
    eid: Eid,
    before: &[(Eid, Value)],
    after: &[(Eid, Value)],
    dirty: &mut BTreeSet<WatchKey>,
) {
    let mut keys = BTreeSet::new();
    keys.extend(before.iter().map(|(k, _)| *k));
    keys.extend(after.iter().map(|(k, _)| *k));
    for k in keys {
        let bv = before.iter().find(|(id, _)| *id == k).map(|(_, v)| v);
        let av = after.iter().find(|(id, _)| *id == k).map(|(_, v)| v);
        if bv != av {
            mark_prop_dirty(k, eid, dirty);
            if k == builtin::PROP_ALIAS {
                for val in [bv, av].into_iter().flatten() {
                    for target in val.ref_targets() {
                        for peer in g.alias_set(target) {
                            dirty.insert(WatchKey::Ref(peer));
                        }
                        dirty.insert(WatchKey::Ref(target));
                    }
                }
                dirty.insert(WatchKey::Ref(eid));
            }
        }
    }
}

fn mark_prop_dirty(k: Eid, eid: Eid, dirty: &mut BTreeSet<WatchKey>) {
    dirty.insert(WatchKey::Prop(k));
    if k == builtin::PROP_STATUS {
        dirty.insert(WatchKey::Tasks);
    } else if matches!(k, builtin::PROP_EXTENDS | builtin::PROP_CLASS_PROPS | builtin::PROP_DEFAULT_VAL) {
        dirty.insert(WatchKey::ClassTree);
        dirty.insert(WatchKey::Tasks);
        if k == builtin::PROP_DEFAULT_VAL {
            dirty.insert(WatchKey::Prop(eid));
        }
    }
}

fn diff_refs(g: &Graph, before: &Node, after: &Node, dirty: &mut BTreeSet<WatchKey>) {
    let b_t: BTreeSet<Eid> = before.link_targets().into_iter().collect();
    let a_t: BTreeSet<Eid> = after.link_targets().into_iter().collect();
    for t in b_t.symmetric_difference(&a_t) {
        for peer in g.alias_set(*t) {
            dirty.insert(WatchKey::Ref(peer));
        }
    }
}
