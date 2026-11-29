//! Query views: List (breadcrumb paths) and Table projections with Logseq closed-option
//! `:block/order` sorting, filters, and grouping (`deps/db/src/logseq/db/common/view.cljs:580-745`).

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::parse::journal_title;
use crate::query::SortDir;
use crate::refs::epoch_ms_to_ymd;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewKind {
    #[default]
    List,
    Table,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub prop: String,
    pub dir: SortDir,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FilterOp {
    Equals(String),
    Contains(String),
    Exists,
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FilterSpec {
    pub prop: String,
    pub op: FilterOp,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryView {
    pub kind: ViewKind,
    pub columns: Vec<String>,
    pub sort: Vec<SortSpec>,
    pub filters: Vec<FilterSpec>,
    pub group_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreadcrumbItem {
    pub eid: Eid,
    pub page_eid: Option<Eid>,
    pub path: Vec<String>,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableData {
    pub columns: Vec<String>,
    pub rows: Vec<(Eid, Vec<String>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewGroup {
    pub label: String,
    pub items: Vec<Eid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewOutput {
    pub ids: Vec<Eid>,
    pub list: Vec<BreadcrumbItem>,
    pub table: TableData,
    pub groups: Vec<ViewGroup>,
}

#[derive(Clone)]
enum SortKey {
    Num(f64),
    Time(i64),
    Closed(usize, String),
    Text(String),
}

impl Graph {
    /// Projects `ids` through `view`'s filters, closed-option sorting, breadcrumbs, table, and groups.
    pub fn evaluate_view(&self, ids: &[Eid], view: &QueryView) -> ViewOutput {
        let mut filtered: Vec<Eid> = ids
            .iter()
            .copied()
            .filter(|&eid| view.filters.iter().all(|f| self.matches_filter(eid, f)))
            .collect();

        if !view.sort.is_empty() {
            filtered.sort_by(|&a, &b| self.compare_eids(a, b, &view.sort));
        }

        let list = filtered.iter().map(|&eid| self.breadcrumb_item(eid)).collect();
        let columns = self.resolve_columns(&filtered, &view.columns);
        let rows = filtered
            .iter()
            .map(|&eid| {
                let cells = columns.iter().map(|col| self.format_cell(eid, col)).collect();
                (eid, cells)
            })
            .collect();

        let groups = match &view.group_by {
            Some(prop) => {
                let mut grouped: BTreeMap<String, Vec<Eid>> = BTreeMap::new();
                for &eid in &filtered {
                    let lbl = self.format_cell(eid, prop);
                    let key = if lbl.is_empty() { "(None)".to_string() } else { lbl };
                    grouped.entry(key).or_default().push(eid);
                }
                grouped.into_iter().map(|(label, items)| ViewGroup { label, items }).collect()
            }
            None => Vec::new(),
        };

        ViewOutput { ids: filtered, list, table: TableData { columns, rows }, groups }
    }

    fn breadcrumb_item(&self, eid: Eid) -> BreadcrumbItem {
        let mut path = Vec::new();
        let mut cur = self.node(eid).and_then(|n| n.parent);
        for _ in 0..self.nodes.len() {
            let Some(p) = cur else { break };
            let Some(pn) = self.node(p) else { break };
            if pn.is_page() {
                path.push(pn.title.clone());
                break;
            }
            path.push(self.display_title(p));
            cur = pn.parent;
        }
        path.reverse();
        BreadcrumbItem {
            eid,
            page_eid: self.page_of(eid),
            path,
            title: self.display_title(eid),
        }
    }

    fn resolve_columns(&self, ids: &[Eid], explicit: &[String]) -> Vec<String> {
        if !explicit.is_empty() {
            return explicit.to_vec();
        }
        let mut cols = vec!["Page".to_string(), "Block".into(), "Status".into(), "Priority".into()];
        let mut extra = Vec::new();
        for &eid in ids {
            let Some(n) = self.node(eid) else { continue };
            for &(k, _) in &n.props {
                if k >= builtin::FIRST_USER
                    && let Some(pn) = self.node(k)
                    && !extra.contains(&pn.title)
                {
                    extra.push(pn.title.clone());
                    if extra.len() >= 4 {
                        break;
                    }
                }
            }
            if extra.len() >= 4 {
                break;
            }
        }
        cols.extend(extra);
        cols
    }

    fn prop_eid_for_col(&self, col: &str) -> Option<Eid> {
        match col.trim().to_ascii_lowercase().as_str() {
            "status" => Some(builtin::PROP_STATUS),
            "priority" => Some(builtin::PROP_PRIORITY),
            "deadline" => Some(builtin::PROP_DEADLINE),
            "scheduled" => Some(builtin::PROP_SCHEDULED),
            other => self.page_by_name(other),
        }
    }

    fn format_cell(&self, eid: Eid, col: &str) -> String {
        let lower = col.trim().to_ascii_lowercase();
        let Some(n) = self.node(eid) else { return String::new() };
        match lower.as_str() {
            "page" => n
                .page
                .and_then(|pe| self.node(pe))
                .map_or_else(|| n.title.clone(), |pn| pn.title.clone()),
            "block" | "title" => self.display_title(eid),
            "created-at" | "created_at" => n.created_at.to_string(),
            "updated-at" | "updated_at" => n.updated_at.to_string(),
            _ => self
                .prop_eid_for_col(col)
                .and_then(|pe| self.effective_property(eid, pe))
                .map_or_else(String::new, |v| self.format_view_value(&v)),
        }
    }

    fn format_view_value(&self, v: &Value) -> String {
        match v {
            Value::Text(s) | Value::Url(s) => s.clone(),
            Value::Num(x) => {
                if x.fract() == 0.0 { format!("{}", *x as i64) } else { format!("{x}") }
            }
            Value::Bool(b) => if *b { "true" } else { "false" }.into(),
            Value::Ref(r) => self.node(*r).map_or_else(|| format!("#{r}"), |rn| rn.title.clone()),
            Value::Date(d) => journal_title(*d),
            Value::DateTime(ms) => journal_title(epoch_ms_to_ymd(*ms)),
            Value::Many(items) => {
                items.iter().map(|i| self.format_view_value(i)).collect::<Vec<_>>().join(", ")
            }
        }
    }

    fn matches_filter(&self, eid: Eid, f: &FilterSpec) -> bool {
        let val = self.format_cell(eid, &f.prop);
        match &f.op {
            FilterOp::Exists => !val.is_empty(),
            FilterOp::Missing => val.is_empty(),
            FilterOp::Equals(want) => val.eq_ignore_ascii_case(want.trim()),
            FilterOp::Contains(sub) => val.to_lowercase().contains(&sub.trim().to_lowercase()),
        }
    }

    fn compare_eids(&self, a: Eid, b: Eid, specs: &[SortSpec]) -> Ordering {
        for spec in specs {
            let ka = self.sort_key(a, &spec.prop);
            let kb = self.sort_key(b, &spec.prop);
            let ord = match (ka, kb) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(va), Some(vb)) => {
                    let base = compare_sort_keys(&va, &vb);
                    if spec.dir == SortDir::Desc { base.reverse() } else { base }
                }
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        a.cmp(&b)
    }

    fn sort_key(&self, eid: Eid, prop: &str) -> Option<SortKey> {
        let n = self.node(eid)?;
        let lower = prop.trim().to_ascii_lowercase();
        match lower.as_str() {
            "page" => {
                let s = n.page.and_then(|pe| self.node(pe)).map(|pn| pn.title.clone()).unwrap_or_default();
                (!s.is_empty()).then(|| SortKey::Text(s.to_lowercase()))
            }
            "block" | "title" => Some(SortKey::Text(self.display_title(eid).to_lowercase())),
            "created-at" | "created_at" => Some(SortKey::Time(n.created_at as i64)),
            "updated-at" | "updated_at" => Some(SortKey::Time(n.updated_at as i64)),
            _ => {
                let prop_eid = self.prop_eid_for_col(prop)?;
                let val = self.effective_property(eid, prop_eid)?;
                let closed = self.closed_values(prop_eid);
                Some(self.value_sort_key(&val, &closed))
            }
        }
    }

    fn value_sort_key(&self, val: &Value, closed: &[Eid]) -> SortKey {
        match val {
            Value::Num(x) => SortKey::Num(*x),
            Value::Date(d) => SortKey::Time(i64::from(*d) * 86_400_000),
            Value::DateTime(ms) => SortKey::Time(*ms),
            Value::Ref(r) => {
                let title = self.node(*r).map_or_else(String::new, |rn| rn.title.to_lowercase());
                if let Some(pos) = closed.iter().position(|x| x == r) {
                    SortKey::Closed(pos, title)
                } else {
                    SortKey::Text(title)
                }
            }
            Value::Many(items) if !items.is_empty() && items.iter().all(|i| matches!(i, Value::Num(_))) => {
                let sum: f64 = items.iter().filter_map(|i| match i { Value::Num(x) => Some(*x), _ => None }).sum();
                SortKey::Num(sum)
            }
            other => SortKey::Text(self.format_view_value(other).to_lowercase()),
        }
    }
}

fn compare_sort_keys(a: &SortKey, b: &SortKey) -> Ordering {
    match (a, b) {
        (SortKey::Num(x), SortKey::Num(y)) => x.total_cmp(y),
        (SortKey::Time(x), SortKey::Time(y)) => x.cmp(y),
        (SortKey::Closed(ia, sa), SortKey::Closed(ib, sb)) => ia.cmp(ib).then_with(|| sa.cmp(sb)),
        (SortKey::Text(sa), SortKey::Text(sb)) => sa.cmp(sb),
        (la, lb) => format_key_cmp(la).cmp(&format_key_cmp(lb)),
    }
}

fn format_key_cmp(k: &SortKey) -> String {
    match k {
        SortKey::Num(x) => format!("{x}"),
        SortKey::Time(t) => format!("{t:020}"),
        SortKey::Closed(i, s) => format!("{i:08}:{s}"),
        SortKey::Text(s) => s.clone(),
    }
}
