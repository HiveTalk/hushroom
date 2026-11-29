//! Template class, discovery, and variable expansion (`<% today|yesterday|tomorrow|time|current page %>`)
//! matching Logseq (`deps/outliner/src/logseq/outliner/template.cljs:8-170`, `op.cljs:242-291`).

use std::collections::BTreeSet;
#[cfg(all(not(windows), not(target_family = "wasm")))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(all(not(windows), target_family = "wasm"))]
use web_time::{SystemTime, UNIX_EPOCH};

use crate::graph::Graph;
use crate::model::{builtin, Eid, Node, Value};
use crate::outliner::{add_unique, set_prop};
use crate::outliner_multi::BlockSpec;
use crate::parse::{journal_title, shift_journal_day, today_local_journal_day};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateCtx {
    pub today_ymd: u32,
    pub time_hm: String,
    pub current_page: Option<Eid>,
}

impl TemplateCtx {
    pub fn now(current_page: Option<Eid>) -> Self {
        Self {
            today_ymd: today_local_journal_day(),
            time_hm: local_hhmm(),
            current_page,
        }
    }

    pub fn with_fixed(today_ymd: u32, time_hm: impl Into<String>, current_page: Option<Eid>) -> Self {
        Self { today_ymd, time_hm: time_hm.into(), current_page }
    }
}

fn local_hhmm() -> String {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin::default();
        // SAFETY: `st` is a valid stack `SYSTEMTIME`.
        unsafe { GetLocalTime(&mut st) };
        format!("{:02}:{:02}", st.hour, st.minute)
    }
    #[cfg(not(windows))]
    {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mins = (secs / 60) % 1_440;
        format!("{:02}:{:02}", mins / 60, mins % 60)
    }
}

fn scan_var_journal_days(text: &str, today_ymd: u32, days: &mut BTreeSet<u32>) {
    let mut rest = text;
    while let Some(start) = rest.find("<%") {
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("%>") else { break };
        match after_open[..end].trim().to_ascii_lowercase().as_str() {
            "today" => {
                days.insert(today_ymd);
            }
            "yesterday" => {
                days.insert(shift_journal_day(today_ymd, -1));
            }
            "tomorrow" => {
                days.insert(shift_journal_day(today_ymd, 1));
            }
            _ => {}
        }
        rest = &after_open[end + 2..];
    }
}

fn collect_spec_days(specs: &[BlockSpec], today_ymd: u32, days: &mut BTreeSet<u32>) {
    for spec in specs {
        scan_var_journal_days(&spec.title, today_ymd, days);
        for (_, v) in &spec.props {
            if let Value::Text(s) = v {
                scan_var_journal_days(s, today_ymd, days);
            }
        }
        collect_spec_days(&spec.children, today_ymd, days);
    }
}

fn resolve_template_string(text: &str, ctx: &TemplateCtx, current_title: &str) -> String {
    if !text.contains("<%") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<%") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("%>") else {
            out.push_str("<%");
            out.push_str(after_open);
            return out;
        };
        let raw_var = after_open[..end].trim();
        let replacement = match raw_var.to_ascii_lowercase().as_str() {
            "" => String::new(),
            "today" => format!("[[{}]]", journal_title(ctx.today_ymd)),
            "yesterday" => format!("[[{}]]", journal_title(shift_journal_day(ctx.today_ymd, -1))),
            "tomorrow" => format!("[[{}]]", journal_title(shift_journal_day(ctx.today_ymd, 1))),
            "time" => ctx.time_hm.clone(),
            "current page" => format!("[[{current_title}]]"),
            _ => raw_var.to_string(),
        };
        out.push_str(&replacement);
        rest = &after_open[end + 2..];
    }
    out.push_str(rest);
    out
}

fn resolve_spec_vars(spec: &mut BlockSpec, ctx: &TemplateCtx, current_title: &str) {
    spec.title = resolve_template_string(&spec.title, ctx, current_title);
    for (_, val) in &mut spec.props {
        if let Value::Text(s) = val {
            *s = resolve_template_string(s, ctx, current_title);
        }
    }
    for child in &mut spec.children {
        resolve_spec_vars(child, ctx, current_title);
    }
}

fn strip_template_marker(title: &str) -> String {
    title
        .replace("#[[Template]]", "")
        .replace("#[[template]]", "")
        .replace("#Template", "")
        .replace("#template", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Graph {
    /// Marks a user page or block as a `#Template` entity (`builtin::CLASS_TEMPLATE`).
    pub fn define_template(&mut self, root_eid: Eid) -> bool {
        if root_eid < builtin::FIRST_USER || self.node(root_eid).is_none() || self.is_recycled(root_eid) {
            return false;
        }
        self.transact(|g| {
            let changed = g.edit(root_eid, |n| add_unique(&mut n.tags, builtin::CLASS_TEMPLATE));
            if changed {
                g.rebuild_refs(root_eid);
            }
            changed
        })
    }

    pub fn is_template(&self, eid: Eid) -> bool {
        eid >= builtin::FIRST_USER
            && !self.is_recycled(eid)
            && self.node(eid).is_some_and(|n| n.tags.contains(&builtin::CLASS_TEMPLATE))
    }

    /// All active template roots (pages or blocks tagged `#Template`).
    pub fn templates(&self) -> Vec<Eid> {
        let mut out: Vec<Eid> = self
            .referrers(builtin::CLASS_TEMPLATE)
            .iter()
            .copied()
            .filter(|&e| self.is_template(e))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Instantiates `template` into `target` (a page or block) using local date/time (`template.cljs:163-170`, `op.cljs:268-291`).
    pub fn apply_template(&mut self, template_eid: Eid, target_eid: Eid) -> Vec<Eid> {
        let ctx = TemplateCtx::now(self.page_of(target_eid));
        self.apply_template_with_ctx(template_eid, target_eid, None, ctx)
    }

    /// Instantiates `template` with explicit [`TemplateCtx`] and optional sibling placement override in one undo step.
    pub fn apply_template_with_ctx(
        &mut self,
        template_eid: Eid,
        target_eid: Eid,
        sibling: Option<bool>,
        mut ctx: TemplateCtx,
    ) -> Vec<Eid> {
        if template_eid < builtin::FIRST_USER
            || target_eid < builtin::FIRST_USER
            || self.is_recycled(template_eid)
            || self.is_recycled(target_eid)
            || self.page_of(target_eid).is_none()
        {
            return Vec::new();
        }
        let Some(mut specs) = self.template_body_specs(template_eid) else {
            return Vec::new();
        };
        if ctx.current_page.is_none() {
            ctx.current_page = self.page_of(target_eid);
        }
        let target_is_page = self.node(target_eid).is_some_and(Node::is_page);
        let as_sibling = if target_is_page {
            false
        } else {
            sibling.unwrap_or_else(|| self.children(target_eid).is_empty())
        };
        let mut needed_days = BTreeSet::new();
        collect_spec_days(&specs, ctx.today_ymd, &mut needed_days);

        self.transact(|g| {
            for day in needed_days {
                g.journal(day);
            }
            let current_title = ctx
                .current_page
                .and_then(|p| g.node(p))
                .map_or_else(|| journal_title(ctx.today_ymd), |n| n.title.clone());
            for spec in &mut specs {
                resolve_spec_vars(spec, &ctx, &current_title);
            }
            let inserted = g.insert_block_tree(target_eid, as_sibling, &specs);
            if let Some(&first) = inserted.first() {
                g.edit(first, |n| {
                    set_prop(&mut n.props, builtin::PROP_USED_TEMPLATE, Some(Value::Ref(template_eid)));
                });
                g.rebuild_refs(first);
            }
            inserted
        })
    }

    fn template_body_specs(&self, template_eid: Eid) -> Option<Vec<BlockSpec>> {
        let children = self.children(template_eid);
        if !children.is_empty() {
            let mut specs = self.extract_block_tree(children);
            for spec in &mut specs {
                spec.tags.retain(|&t| t != builtin::CLASS_TEMPLATE);
            }
            return (!specs.is_empty()).then_some(specs);
        }
        let mut single = self.extract_single_spec(template_eid)?;
        single.tags.retain(|&t| t != builtin::CLASS_TEMPLATE);
        let disp = self.resolve_display_text(&single.title);
        single.title = strip_template_marker(&disp);
        (!single.title.is_empty() || !single.props.is_empty()).then_some(vec![single])
    }
}
