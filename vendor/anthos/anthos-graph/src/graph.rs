//! The store: dense node table plus the indexes Logseq gets from DataScript
//! (uuid, page name, children-by-order, journals, and reverse links for `O(1)` backlinks).
//!
//! Every mutation goes through [`Graph::put`], the only place indexes change, and is recorded
//! as `(eid, before, after)` so a transaction can be undone or redone exactly.

use std::collections::{BTreeMap, HashMap};
#[cfg(not(target_family = "wasm"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_family = "wasm")]
use web_time::{SystemTime, UNIX_EPOCH};

use crate::model::{builtin, Eid, Node, Priority, TaskStatus, Value};
use crate::order::key_between;

pub type GraphDelta = Vec<(Eid, Option<Node>, Option<Node>)>;
type Change = (Eid, Option<Node>, Option<Node>);
const UNDO_LIMIT: usize = 200;

#[derive(Clone, Default)]
pub struct Graph {
    pub(crate) nodes: Vec<Option<Node>>,
    by_uuid: HashMap<u128, Eid>,
    by_name: HashMap<String, Eid>,
    children: HashMap<Eid, Vec<Eid>>,
    pub(crate) ns_children: HashMap<Eid, Vec<Eid>>,
    referrers: HashMap<Eid, Vec<Eid>>,
    journals: BTreeMap<u32, Eid>,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    /// Open transaction: changes in order, plus eid → position for O(1) coalescing.
    pending: Option<(Vec<Change>, HashMap<Eid, usize>)>,
    /// Independent change observer used to capture exact deltas without mutating undo/redo.
    pub(crate) tap: Option<(Vec<Change>, HashMap<Eid, usize>)>,
    uuid_state: u64,
    revision: u64,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Graph {
    /// A new graph containing the built-in classes, properties and closed values.
    pub fn new() -> Self {
        let mut g = Self::empty();
        g.ensure_builtins();
        g
    }

    pub(crate) fn empty() -> Self {
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        Self { uuid_state: seed ^ 0xA5A5_5A5A_C3C3_3C3C, ..Default::default() }
    }

    /// Adds any missing built-in entity (implemented in `schema.rs`, also run after loading an older snapshot).

    pub(crate) fn new_uuid(&mut self) -> u128 {
        loop {
            let hi = splitmix(&mut self.uuid_state) as u128;
            let lo = splitmix(&mut self.uuid_state) as u128;
            // RFC 4122 version 4 / variant 1 bits.
            let u = ((hi << 64 | lo) & !(0xF << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62);
            if !self.by_uuid.contains_key(&u) {
                return u;
            }
        }
    }

    pub(crate) fn blank(
        &mut self,
        title: &str,
        name: Option<String>,
        parent: Option<Eid>,
        page: Option<Eid>,
        order: String,
    ) -> Node {
        let ts = now_ms();
        Node {
            uuid: self.new_uuid(),
            title: title.to_string(),
            name,
            parent,
            page,
            link: None,
            order,
            collapsed: false,
            auto_created: false,
            journal_day: None,
            tags: Vec::new(),
            refs: Vec::new(),
            props: Vec::new(),
            created_at: ts,
            updated_at: ts,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn alloc(&self) -> Eid {
        (self.nodes.len() as Eid).max(builtin::FIRST_USER)
    }

    // ---- the single write path -------------------------------------------------------------

    pub(crate) fn put(&mut self, eid: Eid, new: Option<Node>) {
        self.revision = self.revision.wrapping_add(1);
        let idx = eid as usize;
        if idx >= self.nodes.len() {
            self.nodes.resize(idx + 1, None);
        }
        let old = self.nodes[idx].take();
        if let Some(o) = &old {
            self.unindex(eid, o);
        }
        if let Some(n) = &new {
            self.index(eid, n);
        }
        if let Some((tx, pos)) = self.pending.as_mut() {
            match pos.get(&eid) {
                Some(&i) => tx[i].2 = new.clone(),
                None => {
                    pos.insert(eid, tx.len());
                    tx.push((eid, old.clone(), new.clone()));
                }
            }
        }
        if let Some((tx, pos)) = self.tap.as_mut() {
            match pos.get(&eid) {
                Some(&i) => tx[i].2 = new.clone(),
                None => {
                    pos.insert(eid, tx.len());
                    tx.push((eid, old, new.clone()));
                }
            }
        }
        self.nodes[idx] = new;
    }

    fn index(&mut self, eid: Eid, n: &Node) {
        self.by_uuid.insert(n.uuid, eid);
        let recycled = eid != builtin::PAGE_RECYCLE && n.prop(builtin::PROP_DELETED_AT).is_some();
        if let Some(name) = &n.name
            && !recycled
        {
            self.by_name.insert(name.clone(), eid);
        }
        if let Some(day) = n.journal_day
            && !recycled
        {
            self.journals.insert(day, eid);
        }
        if let Some(parent) = n.parent {
            if n.is_page() {
                let subs = self.ns_children.entry(parent).or_default();
                if !subs.contains(&eid) {
                    subs.push(eid);
                }
            } else {
                let nodes = &self.nodes;
                let sibs = self.children.entry(parent).or_default();
                let pos = sibs.partition_point(|&s| {
                    nodes[s as usize].as_ref().is_some_and(|x| x.order.as_str() <= n.order.as_str())
                });
                sibs.insert(pos, eid);
            }
        }
        for t in n.link_targets() {
            if t != eid {
                self.referrers.entry(t).or_default().push(eid);
            }
        }
    }

    fn unindex(&mut self, eid: Eid, n: &Node) {
        if self.by_uuid.get(&n.uuid) == Some(&eid) {
            self.by_uuid.remove(&n.uuid);
        }
        if let Some(name) = &n.name
            && self.by_name.get(name) == Some(&eid)
        {
            self.by_name.remove(name);
        }
        if let Some(day) = n.journal_day
            && self.journals.get(&day) == Some(&eid)
        {
            self.journals.remove(&day);
        }
        if let Some(parent) = n.parent {
            if n.is_page() {
                remove_from(&mut self.ns_children, parent, eid);
            } else {
                remove_from(&mut self.children, parent, eid);
            }
        }
        for t in n.link_targets() {
            remove_from(&mut self.referrers, t, eid);
        }
    }

    /// Applies `f` to a copy of the node and stores it if anything changed.
    pub(crate) fn edit(&mut self, eid: Eid, f: impl FnOnce(&mut Node)) -> bool {
        let Some(before) = self.node(eid) else { return false };
        let mut n = before.clone();
        f(&mut n);
        if &n == before {
            return false;
        }
        n.updated_at = now_ms();
        self.put(eid, Some(n));
        true
    }

    // ---- transactions & history --------------------------------------------------------------

    /// Groups every change made by `f` into one undo step and returns the resulting delta.
    pub fn transact_with_delta<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (R, GraphDelta) {
        if self.pending.is_some() {
            return (f(self), Vec::new());
        }
        self.pending = Some((Vec::new(), HashMap::new()));
        let out = f(self);
        let tx: GraphDelta =
            self.pending.take().map(|(tx, _)| tx).unwrap_or_default().into_iter().filter(|c| c.1 != c.2).collect();
        if !tx.is_empty() {
            self.undo.push(tx.clone());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        (out, tx)
    }

    /// Groups every change made by `f` into one undo step. Nested calls join the outer one.
    pub fn transact<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.transact_with_delta(f).0
    }

    pub fn undo(&mut self) -> bool {
        let Some(tx) = self.undo.pop() else { return false };
        for (eid, before, _) in tx.iter().rev() {
            self.put(*eid, before.clone());
        }
        self.redo.push(tx);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(tx) = self.redo.pop() else { return false };
        for (eid, _, after) in &tx {
            self.put(*eid, after.clone());
        }
        self.undo.push(tx);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    // ---- reads -------------------------------------------------------------------------------

    pub fn node(&self, eid: Eid) -> Option<&Node> {
        self.nodes.get(eid as usize)?.as_ref()
    }

    /// Children in order. A page's children are its top-level blocks.
    pub fn children(&self, eid: Eid) -> &[Eid] {
        self.children.get(&eid).map_or(&[], Vec::as_slice)
    }

    /// Every node that links to `eid` through a ref, tag, or ref-valued property.
    pub fn referrers(&self, eid: Eid) -> &[Eid] {
        self.referrers.get(&eid).map_or(&[], Vec::as_slice)
    }

    pub fn by_uuid(&self, uuid: u128) -> Option<Eid> {
        self.by_uuid.get(&uuid).copied()
    }

    pub fn page_by_name(&self, title: &str) -> Option<Eid> {
        self.by_name.get(&title.trim().to_lowercase()).copied()
    }

    /// Journals keyed by `yyyymmdd`, oldest first (use `.rev()` for the Logseq journal stream).
    pub fn journals(&self) -> impl DoubleEndedIterator<Item = (u32, Eid)> + '_ {
        self.journals.iter().map(|(d, e)| (*d, *e))
    }

    pub fn journal_by_day(&self, day: u32) -> Option<Eid> {
        self.journals.get(&day).copied()
    }

    /// Journals whose `yyyymmdd` key falls in `[start_day, end_day]`, oldest first.
    pub fn journals_between(&self, start_day: u32, end_day: u32) -> Vec<(u32, Eid)> {
        if start_day > end_day {
            Vec::new()
        } else {
            self.journals.range(start_day..=end_day).map(|(&d, &e)| (d, e)).collect()
        }
    }

    /// User pages (excludes built-ins and recycled items).
    pub fn pages(&self) -> impl Iterator<Item = Eid> + '_ {
        self.user_nodes().filter(|&(e, n)| n.is_page() && !self.is_recycled(e)).map(|(e, _)| e)
    }

    /// User blocks (excludes pages, built-ins, and recycled items).
    pub fn blocks(&self) -> impl Iterator<Item = Eid> + '_ {
        self.user_nodes().filter(|&(e, n)| !n.is_page() && !self.is_recycled(e)).map(|(e, _)| e)
    }

    fn user_nodes(&self) -> impl Iterator<Item = (Eid, &Node)> + '_ {
        self.nodes
            .iter()
            .enumerate()
            .skip(builtin::FIRST_USER as usize)
            .filter_map(|(i, n)| n.as_ref().map(|n| (i as Eid, n)))
    }

    pub fn status(&self, eid: Eid) -> Option<TaskStatus> {
        match self.node(eid)?.prop(builtin::PROP_STATUS)? {
            Value::Ref(e) => TaskStatus::from_eid(*e),
            _ => None,
        }
    }

    pub fn priority(&self, eid: Eid) -> Option<Priority> {
        match self.node(eid)?.prop(builtin::PROP_PRIORITY)? {
            Value::Ref(e) => Priority::from_eid(*e),
            _ => None,
        }
    }

    pub fn property(&self, eid: Eid, key: &str) -> Option<&Value> {
        self.node(eid)?.prop(self.page_by_name(key)?)
    }

    /// Depth-first `(eid, depth)` walk starting at `root` (depth 0). Collapsed blocks hide
    /// their children unless `include_collapsed`.
    pub fn outline(&self, root: Eid, include_collapsed: bool) -> Vec<(Eid, u16)> {
        let mut out = Vec::new();
        let mut stack = vec![(root, 0u16)];
        while let Some((e, d)) = stack.pop() {
            out.push((e, d));
            let open = include_collapsed || e == root || !self.node(e).is_some_and(|n| n.collapsed);
            if open {
                stack.extend(self.children(e).iter().rev().map(|&c| (c, d.saturating_add(1))));
            }
        }
        out
    }

    pub fn page_of(&self, eid: Eid) -> Option<Eid> {
        let n = self.node(eid)?;
        if n.is_page() { Some(eid) } else { n.page }
    }

    /// Order key for a node placed right after `prev` among `parent`'s children
    /// (first when `prev` is `None`), ignoring `exclude` (the node being moved).
    pub(crate) fn order_after(&self, parent: Eid, prev: Option<Eid>, exclude: Option<Eid>) -> String {
        let sibs = self.children(parent);
        // Search from the end: appends (the common case) hit immediately.
        let start = match prev {
            Some(p) => sibs.iter().rposition(|&s| s == p).map_or(sibs.len(), |i| i + 1),
            None => 0,
        };
        let next = sibs[start..].iter().copied().find(|&s| Some(s) != exclude);
        let order = |e: Option<Eid>| e.and_then(|e| self.node(e)).map(|n| n.order.as_str());
        key_between(order(prev), order(next))
    }
}

fn remove_from(map: &mut HashMap<Eid, Vec<Eid>>, key: Eid, eid: Eid) {
    if let Some(list) = map.get_mut(&key) {
        // Lists hold each eid once; recent entries sit at the end.
        if let Some(i) = list.iter().rposition(|&x| x == eid) {
            list.remove(i);
        }
        if list.is_empty() {
            map.remove(&key);
        }
    }
}
