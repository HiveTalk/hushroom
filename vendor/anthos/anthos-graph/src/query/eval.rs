//! Index-planned evaluator for Logseq simple queries
//! (`deps/db/src/logseq/db/frontend/rules.cljc:184-320`, `worker/query_dsl.cljs:245-577`).

use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::model::{builtin, Eid};
use crate::parse::{
    journal_title, parse_uuid, shift_journal_day, today_local_journal_day, ymd_to_epoch_ms,
};
use crate::refs::epoch_ms_to_ymd;
use crate::views::{QueryView, SortSpec};

use super::ast::{parse_query, simplify_query, DateBound, Query, RefSpec};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryCtx {
    pub today: Option<u32>,
    pub now_ms: Option<i64>,
    pub current_page: Option<Eid>,
}

impl QueryCtx {
    pub fn effective_today(self) -> u32 {
        self.today.unwrap_or_else(today_local_journal_day)
    }

    pub fn effective_now_ms(self) -> i64 {
        self.now_ms.unwrap_or_else(|| crate::graph::now_ms() as i64)
    }

    pub fn resolve_day(self, bound: &DateBound) -> u32 {
        let today = self.effective_today();
        match bound {
            DateBound::Today | DateBound::Now => today,
            DateBound::Yesterday => shift_journal_day(today, -1),
            DateBound::Tomorrow => shift_journal_day(today, 1),
            DateBound::RelativeDays(d) => shift_journal_day(today, *d),
            DateBound::Day(ymd) => *ymd,
            DateBound::TimestampMs(ms) => epoch_ms_to_ymd(*ms),
        }
    }

    pub fn resolve_ms(self, bound: &DateBound, end_of_day: bool) -> i64 {
        match bound {
            DateBound::Now => self.effective_now_ms(),
            DateBound::TimestampMs(ms) => *ms,
            other => {
                let d = self.resolve_day(other);
                ymd_to_epoch_ms(d) + if end_of_day { 86_399_999 } else { 0 }
            }
        }
    }
}

impl Graph {
    pub fn run_query(&self, src: &str) -> Result<Vec<Eid>, String> {
        Ok(self.query(&parse_query(src)?))
    }

    pub fn query(&self, q: &Query) -> Vec<Eid> {
        self.query_with_ctx(q, QueryCtx::default())
    }

    pub fn query_with_ctx(&self, q: &Query, ctx: QueryCtx) -> Vec<Eid> {
        let norm = simplify_query(q.clone());
        let mut sort_specs = Vec::new();
        let mut sample_limit = None;
        let ids = self.eval_node(&norm, ctx, &mut sort_specs, &mut sample_limit);
        let mut out: Vec<Eid> = ids
            .into_iter()
            .filter(|&e| self.is_note_block(e) || self.is_note_page(e))
            .collect();
        if !sort_specs.is_empty() {
            let view = QueryView { sort: sort_specs, ..Default::default() };
            out = self.evaluate_view(&out, &view).ids;
        }
        if let Some(n) = sample_limit {
            out.truncate(n);
        }
        out
    }

    /// Evaluates `q` and groups results by owning page EID (`node.page` for blocks, self for pages).
    pub fn query_grouped_by_page(&self, q: &Query, ctx: QueryCtx) -> Vec<(Eid, Vec<Eid>)> {
        let mut by_page: std::collections::BTreeMap<Eid, Vec<Eid>> = Default::default();
        for eid in self.query_with_ctx(q, ctx) {
            let pg = self.page_of(eid).unwrap_or(eid);
            by_page.entry(pg).or_default().push(eid);
        }
        by_page.into_iter().collect()
    }

    pub(crate) fn is_note_block(&self, eid: Eid) -> bool {
        if self.is_recycled(eid) {
            return false;
        }
        let Some(n) = self.node(eid) else { return false };
        if n.is_page() || n.prop(builtin::PROP_WB_SHAPE).is_some() {
            return false;
        }
        !n.page.is_some_and(|p| {
            self.node(p).is_some_and(|pn| pn.tags.contains(&builtin::CLASS_WHITEBOARD))
        })
    }

    pub(crate) fn is_note_page(&self, eid: Eid) -> bool {
        eid >= builtin::FIRST_USER
            && !self.is_recycled(eid)
            && self.node(eid).is_some_and(|n| {
                n.is_page()
                    && !n.tags.contains(&builtin::CLASS_PROPERTY)
                    && !n.tags.contains(&builtin::CLASS_WHITEBOARD)
            })
    }

    pub(crate) fn resolve_ref_spec(&self, spec: &RefSpec, ctx: QueryCtx) -> Option<Eid> {
        match spec {
            RefSpec::DynamicCurrentPage => ctx.current_page,
            RefSpec::DynamicDay(b) => self
                .journal_by_day(ctx.resolve_day(b))
                .or_else(|| self.page_by_name(&journal_title(ctx.resolve_day(b)))),
            RefSpec::Name(name) => {
                let trimmed = name.trim();
                parse_uuid(trimmed).and_then(|u| self.by_uuid(u)).or_else(|| self.page_by_name(trimmed))
            }
        }
    }

    pub(crate) fn resolve_prop_key(&self, key: &str, case_exact: bool) -> Option<Eid> {
        let trimmed = key.trim();
        if case_exact {
            for i in 0..self.nodes.len() {
                if let Some(n) = &self.nodes[i]
                    && n.is_page()
                    && n.title == trimmed
                {
                    return Some(i as Eid);
                }
            }
        }
        self.page_by_name(trimmed)
    }

    fn eval_node(
        &self,
        q: &Query,
        ctx: QueryCtx,
        sorts: &mut Vec<SortSpec>,
        sample: &mut Option<usize>,
    ) -> BTreeSet<Eid> {
        match q {
            Query::And(qs) => self.eval_and(qs, ctx, sorts, sample),
            Query::Or(qs) => qs.iter().flat_map(|c| self.eval_node(c, ctx, sorts, sample)).collect(),
            Query::Not(inner) => {
                let excl = self.eval_node(inner, ctx, sorts, sample);
                self.blocks().filter(|e| self.is_note_block(*e) && !excl.contains(e)).collect()
            }
            Query::Task(markers) => self.eval_task(markers),
            Query::Priority(words) => self.eval_priority(words),
            Query::Page(spec) => self.eval_page(spec, ctx),
            Query::Ref(spec) => self.eval_ref(spec, ctx),
            Query::Tag(tag) => self.eval_tag(tag),
            Query::PageTags(tags) => self.eval_page_tags(tags),
            Query::AllPageTags => self.eval_all_page_tags(),
            Query::Property { key, case_exact, include_private, filter } => {
                self.eval_property(key, *case_exact, *include_private, filter)
            }
            Query::BetweenJournal { start, end } => self.eval_between_journal(start, end, ctx),
            Query::BetweenProp { prop, builtin_ts, start, end } => {
                self.eval_between_prop(prop, *builtin_ts, start, end, ctx)
            }
            Query::Sample(n) => {
                *sample = Some(*n);
                self.blocks().filter(|e| self.is_note_block(*e)).collect()
            }
            Query::SortBy { key, dir } => {
                sorts.push(SortSpec { prop: key.clone(), dir: *dir });
                self.blocks().filter(|e| self.is_note_block(*e)).collect()
            }
            Query::AllBlocks => self.blocks().filter(|e| self.is_note_block(*e)).collect(),
            Query::Text(s) => self.eval_text(s),
        }
    }

    fn eval_and(
        &self,
        qs: &[Query],
        ctx: QueryCtx,
        sorts: &mut Vec<SortSpec>,
        sample: &mut Option<usize>,
    ) -> BTreeSet<Eid> {
        let mut pos = Vec::new();
        let mut neg = Vec::new();
        for c in qs {
            match c {
                Query::Not(inner) => neg.push(inner.as_ref()),
                Query::Sample(n) => *sample = Some(*n),
                Query::SortBy { key, dir } => sorts.push(SortSpec { prop: key.clone(), dir: *dir }),
                Query::AllBlocks => {}
                other => pos.push(other),
            }
        }
        if pos.is_empty() {
            let mut acc: BTreeSet<Eid> = self.blocks().filter(|e| self.is_note_block(*e)).collect();
            for n in neg {
                let excl = self.eval_node(n, ctx, sorts, sample);
                acc.retain(|e| !excl.contains(e));
            }
            return acc;
        }
        pos.sort_by_key(|c| self.estimate_cost(c, ctx));
        let mut acc = self.eval_node(pos[0], ctx, sorts, sample);
        for c in pos.iter().skip(1) {
            if acc.is_empty() {
                return acc;
            }
            match c {
                Query::Text(s) if acc.len() <= 256 => {
                    let needle = s.to_lowercase();
                    acc.retain(|&e| self.display_title(e).to_lowercase().contains(&needle));
                }
                _ => {
                    let sub = self.eval_node(c, ctx, sorts, sample);
                    acc.retain(|e| sub.contains(e));
                }
            }
        }
        for n in neg {
            if acc.is_empty() {
                break;
            }
            let excl = self.eval_node(n, ctx, sorts, sample);
            acc.retain(|e| !excl.contains(e));
        }
        acc
    }

    fn estimate_cost(&self, q: &Query, ctx: QueryCtx) -> usize {
        match q {
            Query::Page(spec) => {
                self.resolve_ref_spec(spec, ctx).map_or(0, |p| self.outline(p, true).len())
            }
            Query::Ref(spec) => self.resolve_ref_spec(spec, ctx).map_or(0, |p| {
                self.alias_set(p)
                    .iter()
                    .map(|&t| self.referrers(t).len() + self.children(t).len())
                    .sum()
            }),
            Query::Tag(tag) => self.resolve_ref_spec(&RefSpec::Name(tag.clone()), ctx).map_or(0, |p| {
                self.class_descendants(p).iter().map(|&c| self.referrers(c).len()).sum()
            }),
            Query::Task(_) => {
                self.class_descendants(builtin::CLASS_TASK).iter().map(|&c| self.referrers(c).len()).sum()
            }
            Query::Priority(_) => {
                self.closed_values(builtin::PROP_PRIORITY).iter().map(|&opt| self.referrers(opt).len()).sum()
            }
            Query::BetweenJournal { start, end } => {
                let (s, e) = (ctx.resolve_day(start), ctx.resolve_day(end));
                self.journals_between(s, e).len().saturating_mul(8)
            }
            Query::Property { key, case_exact, .. } => self
                .resolve_prop_key(key, *case_exact)
                .map_or(0, |p| if p >= builtin::FIRST_USER { self.referrers(p).len().max(8) } else { 10_000 }),
            Query::Or(qs) => qs.iter().map(|c| self.estimate_cost(c, ctx)).sum(),
            Query::Text(_) => usize::MAX,
            _ => 50_000,
        }
    }
}
