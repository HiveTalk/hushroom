//! Reference rebuilding, ancestor `path_refs`, `has_ref`, and backlinks matching Logseq semantics.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::graph::Graph;
use crate::model::{builtin, Eid, TaskStatus, Value};
use crate::parse::{self, Token};

/// Backlinks pointing to a target page/block, grouped by source page (`frontend/handler/page.cljs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkGroup {
    pub page_eid: Eid,
    pub page_title: String,
    pub is_journal: bool,
    pub journal_day: Option<i32>,
    pub block_eids: Vec<Eid>,
    pub filter_tag_eids: Vec<Eid>,
}

/// Converts UTC Unix epoch milliseconds to `yyyymmdd` using H. Hinnant's civil-from-days algorithm.
pub(crate) fn epoch_ms_to_ymd(ms: i64) -> u32 {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y.max(0) * 10_000 + m * 100 + d) as u32
}

fn collect_value_days(val: &Value, out: &mut Vec<u32>) {
    match val {
        Value::Date(d) => out.push(*d),
        Value::DateTime(ms) => out.push(epoch_ms_to_ymd(*ms)),
        Value::Many(items) => {
            for item in items {
                collect_value_days(item, out);
            }
        }
        _ => {}
    }
}

impl Graph {
    /// Recomputes `node.refs` for `eid` from its content links, embed `link`, tags, properties,
    /// and `Date`/`DateTime` values (resolved to existing journal pages), excluding self and
    /// `alias`/`aliases` targets (`pipeline.cljs:65-85,101-132`).
    pub(crate) fn rebuild_refs(&mut self, eid: Eid) {
        let Some(node) = self.node(eid).cloned() else {
            return;
        };

        let mut alias_ids = BTreeSet::new();
        let mut refs = Vec::new();

        for (_, tok) in parse::tokens(&node.title) {
            match tok {
                Token::Page(p) | Token::Tag(p) => {
                    if let Some(target) = self.resolve_page_token(&p) {
                        refs.push(target);
                    }
                }
                Token::Block(u) => {
                    if let Some(target) = self.by_uuid(u) {
                        refs.push(target);
                    }
                }
            }
        }

        if let Some(link_target) = node.link {
            refs.push(link_target);
        }

        refs.extend(node.tags.iter().copied().filter(|&t| t >= builtin::FIRST_USER));

        let mut days = Vec::new();
        for (prop_eid, val) in &node.props {
            let is_alias = self.is_alias_prop(*prop_eid);
            if is_alias {
                alias_ids.extend(val.ref_targets());
                continue;
            }
            if *prop_eid >= builtin::FIRST_USER {
                refs.push(*prop_eid);
                refs.extend(val.ref_targets());
            }
            days.clear();
            collect_value_days(val, &mut days);
            for day in &days {
                if let Some(j_eid) = self.journal_by_day(*day) {
                    refs.push(j_eid);
                }
            }
        }

        refs.retain(|id| *id != eid && !alias_ids.contains(id));
        refs.sort_unstable();
        refs.dedup();

        if refs != node.refs {
            self.edit(eid, |n| n.refs = refs);
        }
    }

    pub(crate) fn rebuild_date_refs_for_day(&mut self, day: u32) {
        let mut days = Vec::new();
        let affected: Vec<Eid> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                let n = slot.as_ref()?;
                let hit = n.props.iter().any(|(k, v)| {
                    if self.is_alias_prop(*k) {
                        return false;
                    }
                    days.clear();
                    collect_value_days(v, &mut days);
                    days.contains(&day)
                });
                hit.then_some(i as Eid)
            })
            .collect();
        for eid in affected {
            self.rebuild_refs(eid);
        }
    }

    fn resolve_page_token(&self, token: &str) -> Option<Eid> {
        let trimmed = token.trim();
        if let Some(u) = parse::parse_uuid(trimmed)
            && let Some(e) = self.by_uuid(u)
        {
            return Some(e);
        }
        self.page_by_name(trimmed)
    }

    fn is_alias_prop(&self, prop_eid: Eid) -> bool {
        if prop_eid == builtin::PROP_ALIAS {
            return true;
        }
        self.node(prop_eid).is_some_and(|p| {
            let name = p.name.as_deref().unwrap_or("");
            name == "alias"
                || name == "aliases"
                || p.title.eq_ignore_ascii_case("alias")
                || p.title.eq_ignore_ascii_case("aliases")
        })
    }

    /// Every ref inherited from `eid`'s ancestor blocks plus `eid`'s own page (`Logseq` `:block/path-refs`).
    pub fn path_refs(&self, eid: Eid) -> Vec<Eid> {
        let Some(start) = self.node(eid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(page) = start.page {
            out.push(page);
        }
        let mut cur = start.parent;
        for _ in 0..self.nodes.len() {
            let Some(p_eid) = cur else { break };
            let Some(parent) = self.node(p_eid) else { break };
            if parent.is_page() {
                out.push(p_eid);
                break;
            }
            out.extend(parent.refs.iter().copied());
            cur = parent.parent;
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// True if `eid` directly references `target` (or any of its aliases) or inherits it through
    /// an ancestor block or page (`Logseq` `:has-ref` rule).
    pub fn has_ref(&self, eid: Eid, target: Eid) -> bool {
        let Some(node) = self.node(eid) else {
            return false;
        };
        let targets = self.alias_set(target);
        let direct = node.link_targets();
        if direct.iter().any(|t| targets.contains(t)) {
            return true;
        }
        let path = self.path_refs(eid);
        path.iter().any(|t| targets.contains(t))
    }

    /// Direct referrers to `target` (or any of its aliases) plus descendants of referring blocks.
    pub fn backlinks(&self, target: Eid) -> Vec<Eid> {
        let mut out = BTreeSet::new();
        let aliases = self.alias_set(target);
        for &t in &aliases {
            for r in self.referrers(t).iter().copied() {
                if self.is_recycled(r) {
                    continue;
                }
                let on_alias_page = self
                    .node(r)
                    .is_some_and(|n| n.page.is_some_and(|p| aliases.contains(&p)));
                if !aliases.contains(&r) && !on_alias_page {
                    out.insert(r);
                    if self.node(r).is_some_and(|n| !n.is_page()) {
                        for (desc, _) in self.outline(r, true).into_iter().skip(1) {
                            if !aliases.contains(&desc) && !self.is_recycled(desc) {
                                out.insert(desc);
                            }
                        }
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    pub fn tasks(&self, status: TaskStatus) -> Vec<Eid> {
        self.referrers(status.eid())
            .iter()
            .copied()
            .filter(|&e| !self.is_recycled(e) && self.status(e) == Some(status))
            .collect()
    }

    /// Groups direct and descendant backlinks to `target` by source page (journals newest first,
    /// then non-journal pages alphabetically) and collects user tag/page filter facets (`page.cljs`).
    pub fn grouped_backlinks(&self, target: Eid) -> Vec<BacklinkGroup> {
        let mut by_page: BTreeMap<Eid, (Vec<Eid>, BTreeSet<Eid>)> = BTreeMap::new();
        for blk in self.backlinks(target) {
            let Some(node) = self.node(blk) else { continue };
            let Some(page_eid) = (if node.is_page() { Some(blk) } else { node.page }) else {
                continue;
            };
            if self.is_recycled(page_eid) {
                continue;
            }
            let entry = by_page.entry(page_eid).or_insert_with(|| (Vec::new(), BTreeSet::new()));
            if !node.is_page() && !entry.0.contains(&blk) {
                entry.0.push(blk);
            }
            for &r in node.refs.iter().chain(&node.tags).chain(&self.path_refs(blk)) {
                if r >= builtin::FIRST_USER
                    && r != target
                    && r != page_eid
                    && !self.is_recycled(r)
                    && self.node(r).is_some_and(|rn| rn.is_page())
                {
                    entry.1.insert(r);
                }
            }
        }
        let mut groups: Vec<BacklinkGroup> = by_page
            .into_iter()
            .filter_map(|(page_eid, (block_eids, facet_set))| {
                let pn = self.node(page_eid)?;
                let mut filter_tag_eids: Vec<Eid> = facet_set.into_iter().collect();
                filter_tag_eids.sort_by_key(|&e| (self.display_title(e).to_lowercase(), e));
                Some(BacklinkGroup {
                    page_eid,
                    page_title: pn.title.clone(),
                    is_journal: pn.journal_day.is_some(),
                    journal_day: pn.journal_day.map(|d| d as i32),
                    block_eids,
                    filter_tag_eids,
                })
            })
            .collect();
        groups.sort_by(|a, b| {
            (!a.is_journal)
                .cmp(&(!b.is_journal))
                .then_with(|| Reverse(a.journal_day.unwrap_or(i32::MIN)).cmp(&Reverse(b.journal_day.unwrap_or(i32::MIN))))
                .then_with(|| a.page_title.to_lowercase().cmp(&b.page_title.to_lowercase()))
                .then_with(|| a.page_eid.cmp(&b.page_eid))
        });
        groups
    }
}
