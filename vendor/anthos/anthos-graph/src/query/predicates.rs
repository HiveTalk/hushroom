//! Individual query predicate evaluators (tasks, priorities, refs, tags, properties, date ranges,
//! and full-text search) (`deps/db/src/logseq/db/frontend/rules.cljc:184-320`).

use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Node, Priority, TaskStatus, Value};
use crate::parse::format_uuid;
use crate::refs::epoch_ms_to_ymd;

use super::ast::{BuiltinTsProp, DateBound, PropFilter, RefSpec};
use super::eval::QueryCtx;

impl Graph {
    pub(super) fn eval_task(&self, markers: &[String]) -> BTreeSet<Eid> {
        let mut out = BTreeSet::new();
        for cls in self.class_descendants(builtin::CLASS_TASK) {
            for &e in self.referrers(cls) {
                if !self.is_note_block(e) || !self.is_instance_of(e, builtin::CLASS_TASK) {
                    continue;
                }
                let Some(val) = self.effective_property(e, builtin::PROP_STATUS) else { continue };
                if markers.is_empty() || self.status_val_matches(&val, markers) {
                    out.insert(e);
                }
            }
        }
        out
    }

    fn status_val_matches(&self, val: &Value, markers: &[String]) -> bool {
        let Value::Ref(r) = val else { return false };
        let label = self.node(*r).map(|n| n.title.as_str()).unwrap_or("");
        markers.iter().any(|m| {
            label.eq_ignore_ascii_case(m)
                || TaskStatus::from_marker(m).is_some_and(|st| st.eid() == *r)
        })
    }

    pub(super) fn eval_priority(&self, words: &[String]) -> BTreeSet<Eid> {
        let mut out = BTreeSet::new();
        for opt_eid in self.closed_values(builtin::PROP_PRIORITY) {
            let label = self.node(opt_eid).map(|n| n.title.as_str()).unwrap_or("");
            let matches_word = words.is_empty()
                || words.iter().any(|w| {
                    label.eq_ignore_ascii_case(w)
                        || Priority::from_word(w).is_some_and(|p| p.eid() == opt_eid)
                });
            if matches_word {
                for &r in self.referrers(opt_eid) {
                    if self.is_note_block(r)
                        && self.effective_property(r, builtin::PROP_PRIORITY)
                            == Some(Value::Ref(opt_eid))
                    {
                        out.insert(r);
                    }
                }
            }
        }
        if let Some(Value::Ref(def_eid)) = self.prop_schema(builtin::PROP_PRIORITY).default_value {
            let label = self.node(def_eid).map(|n| n.title.as_str()).unwrap_or("");
            let matches_def = words.is_empty()
                || words.iter().any(|w| {
                    label.eq_ignore_ascii_case(w)
                        || Priority::from_word(w).is_some_and(|p| p.eid() == def_eid)
                });
            if matches_def {
                for e in self.blocks() {
                    if self.is_note_block(e)
                        && self.effective_property(e, builtin::PROP_PRIORITY)
                            == Some(Value::Ref(def_eid))
                    {
                        out.insert(e);
                    }
                }
            }
        }
        out
    }

    pub(super) fn eval_page(&self, spec: &RefSpec, ctx: QueryCtx) -> BTreeSet<Eid> {
        self.resolve_ref_spec(spec, ctx).map_or_else(BTreeSet::new, |p| {
            self.outline(p, true).into_iter().skip(1).map(|(e, _)| e).collect()
        })
    }

    pub(super) fn eval_ref(&self, spec: &RefSpec, ctx: QueryCtx) -> BTreeSet<Eid> {
        let Some(target) = self.resolve_ref_spec(spec, ctx) else {
            return BTreeSet::new();
        };
        let mut out = BTreeSet::new();
        if !self.node(target).is_some_and(Node::is_page) && self.is_note_block(target) {
            out.insert(target);
        }
        for p in self.alias_set(target) {
            for (e, _) in self.outline(p, true).into_iter().skip(1) {
                if self.is_note_block(e) {
                    out.insert(e);
                }
            }
            for &r in self.referrers(p) {
                if self.is_note_block(r) {
                    out.insert(r);
                    for (desc, _) in self.outline(r, true).into_iter().skip(1) {
                        if self.is_note_block(desc) {
                            out.insert(desc);
                        }
                    }
                }
            }
        }
        out
    }

    pub(super) fn eval_tag(&self, name: &str) -> BTreeSet<Eid> {
        let Some(p) = self.resolve_ref_spec(&RefSpec::Name(name.into()), QueryCtx::default()) else {
            return BTreeSet::new();
        };
        let mut out = BTreeSet::new();
        for cls in self.class_descendants(p) {
            for &r in self.referrers(cls) {
                let Some(n) = self.node(r) else { continue };
                if n.link.is_none() && n.tags.contains(&cls) {
                    if self.is_note_block(r) {
                        out.insert(r);
                        for (desc, _) in self.outline(r, true).into_iter().skip(1) {
                            if self.is_note_block(desc) {
                                out.insert(desc);
                            }
                        }
                    } else if self.is_note_page(r) && r != cls {
                        out.insert(r);
                    }
                }
            }
        }
        out
    }

    pub(super) fn eval_page_tags(&self, tags: &[String]) -> BTreeSet<Eid> {
        let mut wanted = BTreeSet::new();
        for t in tags {
            if let Some(p) = self.page_by_name(t) {
                wanted.extend(self.class_descendants(p));
            }
        }
        self.pages()
            .filter(|&pg| {
                self.is_note_page(pg)
                    && self.node(pg).is_some_and(|n| n.tags.iter().any(|t| wanted.contains(t)))
            })
            .collect()
    }

    pub(super) fn eval_all_page_tags(&self) -> BTreeSet<Eid> {
        self.pages()
            .filter(|&pg| self.node(pg).is_some_and(|n| n.tags.contains(&builtin::CLASS_TAG)))
            .collect()
    }

    pub(super) fn eval_property(
        &self,
        key: &str,
        case_exact: bool,
        include_private: bool,
        filter: &PropFilter,
    ) -> BTreeSet<Eid> {
        let Some(prop_eid) = self.resolve_prop_key(key, case_exact) else {
            return BTreeSet::new();
        };
        let schema = self.prop_schema(prop_eid);
        if !schema.public && !include_private {
            return BTreeSet::new();
        }
        self.property_candidates(prop_eid)
            .into_iter()
            .filter(|&e| {
                (self.is_note_block(e) || self.is_note_page(e))
                    && self.effective_property(e, prop_eid).is_some_and(|v| match filter {
                        PropFilter::Exists => true,
                        PropFilter::Equals { raw, quoted } => self.prop_value_matches(&v, raw, *quoted),
                    })
            })
            .collect()
    }

    fn property_candidates(&self, prop_eid: Eid) -> BTreeSet<Eid> {
        if prop_eid < builtin::FIRST_USER {
            return self.blocks().chain(self.pages()).collect();
        }
        let mut out: BTreeSet<Eid> = self.referrers(prop_eid).iter().copied().collect();
        if self.prop_schema(prop_eid).default_value.is_some() {
            for &cls in self.referrers(prop_eid) {
                if self.node(cls).is_some_and(|n| {
                    n.is_page()
                        && n.prop(builtin::PROP_CLASS_PROPS)
                            .is_some_and(|v| v.ref_targets().contains(&prop_eid))
                }) {
                    for desc in self.class_descendants(cls) {
                        out.extend(self.referrers(desc).iter().copied());
                    }
                }
            }
        }
        out
    }

    pub(crate) fn prop_value_matches(&self, v: &Value, raw: &str, quoted: bool) -> bool {
        let want_l = raw.trim().to_lowercase();
        match v {
            Value::Many(items) => items.iter().any(|x| self.prop_value_matches(x, raw, quoted)),
            Value::Text(t) | Value::Url(t) => t.to_lowercase() == want_l,
            Value::Num(x) => raw.trim().parse::<f64>().is_ok_and(|w| w == *x),
            Value::Bool(b) => want_l == if *b { "true" } else { "false" },
            Value::Date(d) => raw.replace('-', "") == d.to_string(),
            Value::DateTime(ms) => {
                raw.trim().parse::<i64>().is_ok_and(|w| w == *ms)
                    || raw.replace('-', "") == epoch_ms_to_ymd(*ms).to_string()
            }
            Value::Ref(e) => {
                if quoted && raw.starts_with("[[") && raw.ends_with("]]") {
                    return false;
                }
                let inner = raw.trim().trim_start_matches("[[").trim_end_matches("]]").trim();
                let target_by_id = parse_uuid_opt(inner).and_then(|u| self.by_uuid(u));
                self.alias_set(*e).into_iter().any(|peer| {
                    target_by_id == Some(peer)
                        || self.node(peer).is_some_and(|n| {
                            n.title.eq_ignore_ascii_case(inner)
                                || format_uuid(n.uuid).eq_ignore_ascii_case(inner)
                        })
                })
            }
        }
    }

    pub(super) fn eval_between_journal(
        &self,
        start: &DateBound,
        end: &DateBound,
        ctx: QueryCtx,
    ) -> BTreeSet<Eid> {
        let s = ctx.resolve_day(start);
        let e = ctx.resolve_day(end);
        let mut out = BTreeSet::new();
        for (_, j_eid) in self.journals_between(s, e) {
            for (blk, _) in self.outline(j_eid, true).into_iter().skip(1) {
                if self.is_note_block(blk) {
                    out.insert(blk);
                }
            }
        }
        out
    }

    pub(super) fn eval_between_prop(
        &self,
        prop: &str,
        builtin_ts: Option<BuiltinTsProp>,
        start: &DateBound,
        end: &DateBound,
        ctx: QueryCtx,
    ) -> BTreeSet<Eid> {
        let s_ms = ctx.resolve_ms(start, false);
        let e_ms = ctx.resolve_ms(end, true);
        let (s_day, e_day) = (ctx.resolve_day(start), ctx.resolve_day(end));
        if let Some(ts) = builtin_ts {
            return self
                .blocks()
                .filter(|&id| {
                    self.is_note_block(id)
                        && self.node(id).is_some_and(|n| {
                            let val = match ts {
                                BuiltinTsProp::CreatedAt => n.created_at as i64,
                                BuiltinTsProp::UpdatedAt => n.updated_at as i64,
                            };
                            val >= s_ms && val <= e_ms
                        })
                })
                .collect();
        }
        let Some(prop_eid) = self.page_by_name(prop) else {
            return BTreeSet::new();
        };
        self.property_candidates(prop_eid)
            .into_iter()
            .filter(|&id| {
                self.is_note_block(id)
                    && self.effective_property(id, prop_eid).is_some_and(|v| match v {
                        Value::Date(d) => d >= s_day && d <= e_day,
                        Value::DateTime(ms) => ms >= s_ms && ms <= e_ms,
                        _ => false,
                    })
            })
            .collect()
    }

    pub(super) fn eval_text(&self, s: &str) -> BTreeSet<Eid> {
        let needle = s.to_lowercase();
        self.blocks()
            .filter(|&e| self.is_note_block(e) && self.display_title(e).to_lowercase().contains(&needle))
            .collect()
    }
}

fn parse_uuid_opt(s: &str) -> Option<u128> {
    crate::parse::parse_uuid(s)
}
