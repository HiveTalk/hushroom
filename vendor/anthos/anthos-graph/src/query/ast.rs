//! Logseq simple-query DSL AST, parser, date bounds, and query simplifier
//! (`deps/db/src/logseq/db/frontend/query_dsl.cljs:14-64`, `worker/query_dsl.cljs:245-577`).

use crate::validate::parse_journal_title_day;
use super::lex::{lex, Tok};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinTsProp {
    CreatedAt,
    UpdatedAt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DateBound {
    Today,
    Yesterday,
    Tomorrow,
    Now,
    RelativeDays(i32),
    Day(u32),
    TimestampMs(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefSpec {
    Name(String),
    DynamicCurrentPage,
    DynamicDay(DateBound),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropFilter {
    Exists,
    Equals { raw: String, quoted: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Query {
    And(Vec<Query>),
    Or(Vec<Query>),
    Not(Box<Query>),
    /// Empty vec matches any task status; non-empty matches listed markers or status titles.
    Task(Vec<String>),
    Priority(Vec<String>),
    Page(RefSpec),
    Ref(RefSpec),
    Tag(String),
    PageTags(Vec<String>),
    AllPageTags,
    Property {
        key: String,
        case_exact: bool,
        include_private: bool,
        filter: PropFilter,
    },
    BetweenJournal {
        start: DateBound,
        end: DateBound,
    },
    BetweenProp {
        prop: String,
        builtin_ts: Option<BuiltinTsProp>,
        start: DateBound,
        end: DateBound,
    },
    Sample(usize),
    SortBy {
        key: String,
        dir: SortDir,
    },
    AllBlocks,
    Text(String),
}

#[derive(Clone, Debug)]
struct Arg {
    text: String,
    quoted: bool,
    is_page_ref: bool,
    dyn_var: Option<String>,
}

/// Parses a Logseq simple query. Unparenthesized plain words become a full-text search.
pub fn parse_query(src: &str) -> Result<Query, String> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err("empty query".into());
    }
    let structured = trimmed.starts_with('(')
        || trimmed.starts_with("[[")
        || trimmed.starts_with("<%")
        || trimmed.starts_with('#')
        || trimmed.starts_with('"')
        || trimmed.starts_with('[');
    if !structured && !trimmed.contains(['(', '"']) && !trimmed.contains("[[") {
        return Ok(Query::Text(trimmed.into()));
    }
    let toks = lex(trimmed)?;
    let mut i = 0;
    let mut all = Vec::new();
    while i < toks.len() {
        all.push(parse_expr(&toks, &mut i)?);
    }
    let q = if all.len() == 1 { all.remove(0) } else { Query::And(all) };
    Ok(simplify_query(q))
}

/// Normalizes boolean structure and places `Not` / post-modifiers after positive clauses
/// (`query_dsl.cljs:27-64`, `worker/query_dsl.cljs:615-690`).
pub fn simplify_query(q: Query) -> Query {
    match q {
        Query::And(items) => {
            let mut pos = Vec::new();
            let mut neg = Vec::new();
            let mut mods = Vec::new();
            for item in items {
                match simplify_query(item) {
                    Query::And(inner) => {
                        for sub in inner {
                            push_and_part(sub, &mut pos, &mut neg, &mut mods);
                        }
                    }
                    other => push_and_part(other, &mut pos, &mut neg, &mut mods),
                }
            }
            let mut ordered = Vec::with_capacity(pos.len() + neg.len() + mods.len());
            ordered.extend(pos);
            ordered.extend(neg);
            ordered.extend(mods);
            match ordered.len() {
                0 => Query::AllBlocks,
                1 => ordered.remove(0),
                _ => Query::And(ordered),
            }
        }
        Query::Or(items) => {
            let mut flat = Vec::new();
            for item in items {
                match simplify_query(item) {
                    Query::Or(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.len() == 1 { flat.remove(0) } else { Query::Or(flat) }
        }
        Query::Not(inner) => Query::Not(Box::new(simplify_query(*inner))),
        other => other,
    }
}

fn push_and_part(q: Query, pos: &mut Vec<Query>, neg: &mut Vec<Query>, mods: &mut Vec<Query>) {
    match q {
        Query::AllBlocks => {}
        Query::Not(_) => neg.push(q),
        Query::Sample(_) | Query::SortBy { .. } => mods.push(q),
        other => pos.push(other),
    }
}

fn parse_expr(toks: &[Tok], i: &mut usize) -> Result<Query, String> {
    let tok = toks.get(*i).ok_or("unexpected end of query")?;
    *i += 1;
    match tok {
        Tok::Atom(s) | Tok::Quoted(s) => Ok(Query::Text(s.clone())),
        Tok::PageRef(p) => Ok(Query::Ref(RefSpec::Name(p.clone()))),
        Tok::DynVar(v) => Ok(Query::Ref(parse_dyn_var(v)?)),
        Tok::HashTag(t) => Ok(Query::Tag(t.clone())),
        Tok::Close | Tok::BrackClose => Err("unexpected closing delimiter".into()),
        Tok::BrackOpen => Err("unexpected `[` outside operator arguments".into()),
        Tok::Open => {
            let Some(Tok::Atom(head)) = toks.get(*i) else {
                return Err("expected an operator after `(`".into());
            };
            let head = head.to_ascii_lowercase();
            *i += 1;
            match head.as_str() {
                "and" | "or" | "not" => parse_bool_op(&head, toks, i),
                _ => parse_clause_op(&head, toks, i),
            }
        }
    }
}

fn parse_bool_op(head: &str, toks: &[Tok], i: &mut usize) -> Result<Query, String> {
    let mut args = Vec::new();
    while toks.get(*i) != Some(&Tok::Close) {
        if *i >= toks.len() {
            return Err("missing `)`".into());
        }
        args.push(parse_expr(toks, i)?);
    }
    *i += 1;
    Ok(match head {
        "and" => Query::And(args),
        "or" => Query::Or(args),
        _ => Query::Not(Box::new(if args.len() == 1 {
            args.remove(0)
        } else {
            Query::And(args)
        })),
    })
}

fn push_arg_tok(tok: &Tok, allow_dyn: bool, args: &mut Vec<Arg>) -> Result<(), String> {
    match tok {
        Tok::Atom(s) | Tok::HashTag(s) => args.push(Arg { text: s.clone(), quoted: false, is_page_ref: false, dyn_var: None }),
        Tok::Quoted(s) => args.push(Arg { text: s.clone(), quoted: true, is_page_ref: false, dyn_var: None }),
        Tok::PageRef(p) => args.push(Arg { text: p.clone(), quoted: false, is_page_ref: true, dyn_var: None }),
        Tok::DynVar(v) if allow_dyn => args.push(Arg { text: v.clone(), quoted: false, is_page_ref: false, dyn_var: Some(v.clone()) }),
        _ if !allow_dyn => return Err("unexpected token inside `[...]`".into()),
        _ => return Err("unexpected nested delimiter in clause".into()),
    }
    Ok(())
}

fn read_args(toks: &[Tok], i: &mut usize) -> Result<Vec<Arg>, String> {
    let mut args = Vec::new();
    while toks.get(*i) != Some(&Tok::Close) {
        let tok = toks.get(*i).ok_or("missing `)`")?;
        *i += 1;
        if let Tok::BrackOpen = tok {
            while toks.get(*i) != Some(&Tok::BrackClose) {
                let inner = toks.get(*i).ok_or("missing `]`")?;
                *i += 1;
                push_arg_tok(inner, false, &mut args)?;
            }
            *i += 1;
        } else {
            push_arg_tok(tok, true, &mut args)?;
        }
    }
    *i += 1;
    Ok(args)
}

fn parse_clause_op(head: &str, toks: &[Tok], i: &mut usize) -> Result<Query, String> {
    let args = read_args(toks, i)?;
    match head {
        "task" | "todo" => Ok(Query::Task(
            args.into_iter().map(|a| a.text).filter(|s| !s.trim().is_empty()).collect(),
        )),
        "priority" => Ok(Query::Priority(
            args.into_iter().map(|a| a.text).filter(|s| !s.trim().is_empty()).collect(),
        )),
        "page" => {
            let arg = args.into_iter().next().ok_or("page needs an argument")?;
            Ok(Query::Page(arg_to_ref(arg)?))
        }
        "ref" | "page-ref" => {
            let arg = args.into_iter().next().ok_or("ref needs an argument")?;
            Ok(Query::Ref(arg_to_ref(arg)?))
        }
        "tag" | "tags" => {
            let tags: Vec<Query> = args.into_iter().map(|a| Query::Tag(a.text)).collect();
            if tags.is_empty() {
                Err("tags needs at least one tag".into())
            } else if tags.len() == 1 {
                Ok(tags.into_iter().next().unwrap())
            } else {
                Ok(Query::Or(tags))
            }
        }
        "page-tags" => Ok(Query::PageTags(args.into_iter().map(|a| a.text).collect())),
        "all-page-tags" => Ok(Query::AllPageTags),
        "property" | "private-property" | "has-property" => {
            let mut it = args.into_iter();
            let raw_key = it.next().ok_or("property needs a key")?.text;
            let key = normalize_prop_key(&raw_key);
            let case_exact = key.chars().any(char::is_uppercase);
            let include_private = head == "private-property";
            let filter = if head == "has-property" {
                PropFilter::Exists
            } else if let Some(v) = it.next() {
                PropFilter::Equals { raw: v.text, quoted: v.quoted }
            } else {
                PropFilter::Exists
            };
            Ok(Query::Property { key, case_exact, include_private, filter })
        }
        "between" => match args.len() {
            2 => Ok(Query::BetweenJournal {
                start: parse_date_bound(&args[0])?,
                end: parse_date_bound(&args[1])?,
            }),
            3 => {
                let prop = normalize_prop_key(&args[0].text);
                let builtin_ts = match prop.to_ascii_lowercase().as_str() {
                    "created-at" | "created_at" | "block/created-at" => Some(BuiltinTsProp::CreatedAt),
                    "updated-at" | "updated_at" | "block/updated-at" => Some(BuiltinTsProp::UpdatedAt),
                    _ => None,
                };
                Ok(Query::BetweenProp {
                    prop,
                    builtin_ts,
                    start: parse_date_bound(&args[1])?,
                    end: parse_date_bound(&args[2])?,
                })
            }
            _ => Err("between expects 2 date args or `(between prop start end)`".into()),
        },
        "sample" => {
            let raw = args.into_iter().next().ok_or("sample needs an integer count")?.text;
            let n = raw.trim().parse::<usize>().map_err(|_| format!("invalid sample size `{raw}`"))?;
            Ok(Query::Sample(n))
        }
        "sort-by" => {
            let mut it = args.into_iter();
            let key = normalize_prop_key(&it.next().ok_or("sort-by needs a property key")?.text);
            let dir = match it.next().map(|a| a.text.to_ascii_lowercase()).as_deref() {
                Some("asc") => SortDir::Asc,
                _ => SortDir::Desc,
            };
            Ok(Query::SortBy { key, dir })
        }
        "page-all" => Ok(Query::AllBlocks),
        "full-text" | "text" => {
            let arg = args.into_iter().next().ok_or("text needs a query string")?;
            Ok(Query::Text(arg.text))
        }
        other => Err(format!("unknown query operator `{other}`")),
    }
}

fn normalize_prop_key(raw: &str) -> String {
    let trimmed = raw.trim();
    for prefix in [":user.property/", "user.property/", ":logseq.property/", "logseq.property/", ":"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.to_string();
        }
    }
    trimmed.to_string()
}

fn arg_to_ref(arg: Arg) -> Result<RefSpec, String> {
    if let Some(v) = arg.dyn_var {
        parse_dyn_var(&v)
    } else {
        let _ = (arg.quoted, arg.is_page_ref);
        Ok(RefSpec::Name(arg.text))
    }
}

fn parse_dyn_var(raw: &str) -> Result<RefSpec, String> {
    let clean = raw.trim().to_ascii_lowercase();
    let normalized: String = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized == "current page" || normalized == "current-page" {
        return Ok(RefSpec::DynamicCurrentPage);
    }
    Ok(RefSpec::DynamicDay(parse_date_str(&normalized)?))
}

fn parse_date_bound(arg: &Arg) -> Result<DateBound, String> {
    if let Some(v) = &arg.dyn_var {
        return parse_date_str(v);
    }
    parse_date_str(&arg.text)
}

pub(crate) fn parse_date_str(raw: &str) -> Result<DateBound, String> {
    let s = raw.trim().trim_start_matches("[[").trim_end_matches("]]").trim();
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "today" => return Ok(DateBound::Today),
        "yesterday" => return Ok(DateBound::Yesterday),
        "tomorrow" => return Ok(DateBound::Tomorrow),
        "now" => return Ok(DateBound::Now),
        _ => {}
    }
    if let Some(unit) = lower.chars().last().filter(|c| matches!(c, 'd' | 'w' | 'm' | 'y'))
        && let Ok(num) = lower[..lower.len() - 1].parse::<i32>()
    {
        let mult = match unit {
            'd' => 1,
            'w' => 7,
            'm' => 30,
            _ => 365,
        };
        return Ok(DateBound::RelativeDays(num * mult));
    }
    if let Some(day) = parse_journal_title_day(s) {
        return Ok(DateBound::Day(day));
    }
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 8
        && let Ok(day) = digits.parse::<u32>()
    {
        return Ok(DateBound::Day(day));
    }
    if let Ok(ms) = s.parse::<i64>() {
        return Ok(DateBound::TimestampMs(ms));
    }
    Err(format!("invalid query date `{s}`"))
}
