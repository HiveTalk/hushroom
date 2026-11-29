//! Recycle bin: soft-delete, restore with original parent/order, and retention purge
//! matching Logseq (`deps/outliner/src/logseq/outliner/recycle.cljs:12-337`).

use std::cmp::Reverse;

use crate::graph::{now_ms, Graph};
use crate::model::{builtin, Eid, Node, Value};
use crate::outliner::set_prop;

/// Default retention window before recycled items become eligible for automatic purge (30 days).
pub const DEFAULT_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecycledEntry {
    pub eid: Eid,
    pub is_page: bool,
    pub title: String,
    pub deleted_at_ms: i64,
    pub orig_parent: Option<Eid>,
    pub orig_page: Option<Eid>,
}

fn ref_prop(n: &Node, key: Eid) -> Option<Eid> {
    match n.prop(key)? {
        Value::Ref(e) => Some(*e),
        _ => None,
    }
}

fn text_prop(n: &Node, key: Eid) -> Option<String> {
    match n.prop(key)? {
        Value::Text(s) => Some(s.clone()),
        _ => None,
    }
}

fn deleted_at_prop(n: &Node) -> Option<i64> {
    match n.prop(builtin::PROP_DELETED_AT)? {
        Value::DateTime(ms) => Some(*ms),
        _ => None,
    }
}

fn clear_recycle_props(n: &mut Node) {
    set_prop(&mut n.props, builtin::PROP_DELETED_AT, None);
    set_prop(&mut n.props, builtin::PROP_RECYCLE_ORIG_PARENT, None);
    set_prop(&mut n.props, builtin::PROP_RECYCLE_ORIG_PAGE, None);
    set_prop(&mut n.props, builtin::PROP_RECYCLE_ORIG_ORDER, None);
}

impl Graph {
    /// True if `eid` is the Recycle page, directly soft-deleted, or belongs to a recycled page/subtree.
    pub fn is_recycled(&self, eid: Eid) -> bool {
        if eid == builtin::PAGE_RECYCLE {
            return true;
        }
        let Some(n) = self.node(eid) else {
            return false;
        };
        if n.prop(builtin::PROP_DELETED_AT).is_some()
            || n.parent == Some(builtin::PAGE_RECYCLE)
            || n.page == Some(builtin::PAGE_RECYCLE)
        {
            return true;
        }
        n.page
            .filter(|&p| p != eid)
            .and_then(|p| self.node(p))
            .is_some_and(|pn| {
                pn.prop(builtin::PROP_DELETED_AT).is_some()
                    || pn.parent == Some(builtin::PAGE_RECYCLE)
            })
    }

    /// Soft-deleted root pages and block subtrees ordered newest first (`recycle.cljs:15-101`).
    pub fn recycled_entries(&self) -> Vec<RecycledEntry> {
        let mut out = Vec::new();
        for (i, slot) in self.nodes.iter().enumerate().skip(builtin::FIRST_USER as usize) {
            let Some(n) = slot.as_ref() else { continue };
            let Some(deleted_at_ms) = deleted_at_prop(n) else { continue };
            out.push(RecycledEntry {
                eid: i as Eid,
                is_page: n.is_page(),
                title: self.display_title(i as Eid),
                deleted_at_ms,
                orig_parent: ref_prop(n, builtin::PROP_RECYCLE_ORIG_PARENT),
                orig_page: ref_prop(n, builtin::PROP_RECYCLE_ORIG_PAGE),
            });
        }
        out.sort_by_key(|e| (Reverse(e.deleted_at_ms), e.eid));
        out
    }

    /// Soft-deletes top-level selected blocks into `Recycle` (`recycle.cljs:127-157`).
    pub fn recycle_blocks(&mut self, selection: &[Eid]) -> bool {
        self.recycle_blocks_at(selection, now_ms() as i64)
    }

    pub fn recycle_blocks_at(&mut self, selection: &[Eid], timestamp_ms: i64) -> bool {
        let top = self.top_level_selection(selection);
        if top.is_empty() {
            return false;
        }
        self.transact(|g| {
            for b in top {
                let Some(orig) = g.node(b).cloned() else { continue };
                let prev = g.children(builtin::PAGE_RECYCLE).last().copied();
                let recycle_order = g.order_after(builtin::PAGE_RECYCLE, prev, Some(b));
                let desc_ids: Vec<Eid> =
                    g.outline(b, true).into_iter().skip(1).map(|(d, _)| d).collect();
                g.edit(b, |n| {
                    set_prop(&mut n.props, builtin::PROP_DELETED_AT, Some(Value::DateTime(timestamp_ms)));
                    set_prop(
                        &mut n.props,
                        builtin::PROP_RECYCLE_ORIG_PARENT,
                        orig.parent.map(Value::Ref),
                    );
                    set_prop(
                        &mut n.props,
                        builtin::PROP_RECYCLE_ORIG_PAGE,
                        orig.page.map(Value::Ref),
                    );
                    set_prop(
                        &mut n.props,
                        builtin::PROP_RECYCLE_ORIG_ORDER,
                        Some(Value::Text(orig.order.clone())),
                    );
                    n.parent = Some(builtin::PAGE_RECYCLE);
                    n.page = Some(builtin::PAGE_RECYCLE);
                    n.order = recycle_order;
                });
                for desc in desc_ids {
                    g.edit(desc, |n| n.page = Some(builtin::PAGE_RECYCLE));
                }
            }
            true
        })
    }

    /// Soft-deletes a user page (keeping its blocks intact under the hidden page) (`recycle.cljs:159-180`).
    pub fn recycle_page(&mut self, page: Eid) -> bool {
        self.recycle_page_at(page, now_ms() as i64)
    }

    pub fn recycle_page_at(&mut self, page: Eid, timestamp_ms: i64) -> bool {
        if page < builtin::FIRST_USER || self.is_recycled(page) {
            return false;
        }
        let Some(orig) = self.node(page).filter(|n| n.is_page()).cloned() else {
            return false;
        };
        self.transact(|g| {
            g.edit(page, |n| {
                set_prop(&mut n.props, builtin::PROP_DELETED_AT, Some(Value::DateTime(timestamp_ms)));
                set_prop(
                    &mut n.props,
                    builtin::PROP_RECYCLE_ORIG_PARENT,
                    orig.parent.map(Value::Ref),
                );
                set_prop(&mut n.props, builtin::PROP_RECYCLE_ORIG_PAGE, Some(Value::Ref(page)));
                set_prop(
                    &mut n.props,
                    builtin::PROP_RECYCLE_ORIG_ORDER,
                    Some(Value::Text(orig.order.clone())),
                );
                n.parent = Some(builtin::PAGE_RECYCLE);
            })
        })
    }

    /// Restores a soft-deleted page or block subtree back to its original parent/order,
    /// falling back to original page or today's journal if ancestors are gone (`recycle.cljs:186-288`).
    pub fn restore_recycled(&mut self, eid: Eid) -> bool {
        if eid < builtin::FIRST_USER {
            return false;
        }
        let Some(node) = self.node(eid).cloned() else {
            return false;
        };
        if node.prop(builtin::PROP_DELETED_AT).is_none() {
            return false;
        }
        if node.is_page() {
            return self.restore_recycled_page(eid, &node);
        }
        self.restore_recycled_block(eid, &node)
    }

    fn restore_recycled_page(&mut self, eid: Eid, node: &Node) -> bool {
        let orig_parent = ref_prop(node, builtin::PROP_RECYCLE_ORIG_PARENT)
            .filter(|&p| p >= builtin::FIRST_USER && self.node(p).is_some() && !self.is_recycled(p));
        let orig_order = text_prop(node, builtin::PROP_RECYCLE_ORIG_ORDER).unwrap_or_default();
        let unique_title = if self.page_by_name(&node.title).is_some_and(|e| e != eid) {
            let mut candidate = format!("{} (restored)", node.title);
            let mut suffix = 2usize;
            while self.page_by_name(&candidate).is_some_and(|e| e != eid) {
                candidate = format!("{} (restored {suffix})", node.title);
                suffix += 1;
            }
            Some(candidate)
        } else {
            None
        };
        self.transact(|g| {
            g.edit(eid, |n| {
                clear_recycle_props(n);
                n.parent = orig_parent;
                n.order = orig_order;
                if let Some(ref title) = unique_title {
                    n.title = title.clone();
                    n.name = Some(title.to_lowercase());
                }
            })
        })
    }

    fn restore_recycled_block(&mut self, eid: Eid, node: &Node) -> bool {
        let orig_parent = ref_prop(node, builtin::PROP_RECYCLE_ORIG_PARENT)
            .filter(|&p| p >= builtin::FIRST_USER && self.node(p).is_some() && !self.is_recycled(p));
        let orig_page = ref_prop(node, builtin::PROP_RECYCLE_ORIG_PAGE)
            .filter(|&p| p >= builtin::FIRST_USER && self.node(p).is_some() && !self.is_recycled(p));
        let saved_order = text_prop(node, builtin::PROP_RECYCLE_ORIG_ORDER);

        self.transact(|g| {
            let (target_parent, target_page, target_order) = if let Some(p) = orig_parent
                && let Some(pg) = g.page_of(p)
                && !g.is_recycled(pg)
            {
                let taken = |ord: &str| {
                    g.children(p)
                        .iter()
                        .any(|&s| g.node(s).is_some_and(|sn| sn.order == ord))
                };
                let order = match saved_order.as_deref() {
                    Some(ord) if !ord.is_empty() && !taken(ord) => ord.to_string(),
                    _ => g.order_after(p, g.children(p).last().copied(), None),
                };
                (p, pg, order)
            } else if let Some(pg) = orig_page {
                let order = g.order_after(pg, g.children(pg).last().copied(), None);
                (pg, pg, order)
            } else {
                let pg = g.today_journal();
                let order = g.order_after(pg, g.children(pg).last().copied(), None);
                (pg, pg, order)
            };

            let desc_ids: Vec<Eid> =
                g.outline(eid, true).into_iter().skip(1).map(|(d, _)| d).collect();
            g.edit(eid, |n| {
                clear_recycle_props(n);
                n.parent = Some(target_parent);
                n.page = Some(target_page);
                n.order = target_order;
            });
            for desc in desc_ids {
                g.edit(desc, |n| n.page = Some(target_page));
            }
            true
        })
    }

    /// Permanently deletes a soft-deleted page or block subtree (`recycle.cljs:290-310`).
    pub fn purge_recycled(&mut self, eid: Eid) -> bool {
        if eid < builtin::FIRST_USER || !self.node(eid).is_some_and(|n| deleted_at_prop(n).is_some()) {
            return false;
        }
        self.transact(|g| {
            g.remove_subtree(eid);
            true
        })
    }

    /// Permanently removes recycled items whose `deleted_at <= now_ms - retention_ms` (`recycle.cljs:312-337`).
    pub fn purge_expired_recycled(&mut self, retention_ms: i64, now_timestamp_ms: i64) -> usize {
        let cutoff = now_timestamp_ms.saturating_sub(retention_ms);
        let expired: Vec<Eid> = self
            .recycled_entries()
            .into_iter()
            .filter(|e| e.deleted_at_ms <= cutoff)
            .map(|e| e.eid)
            .collect();
        if expired.is_empty() {
            return 0;
        }
        self.transact(|g| {
            let mut purged = 0usize;
            for eid in expired {
                if g.node(eid).is_some_and(|n| deleted_at_prop(n).is_some()) {
                    g.remove_subtree(eid);
                    purged += 1;
                }
            }
            purged
        })
    }
}
