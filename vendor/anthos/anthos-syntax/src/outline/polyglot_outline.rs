//! Polyglot Structural Outline Extractors for Go, C/C++, HTML, CSS, and SQL
//! (`anthos_syntax::outline::polyglot_outline`).

use super::brace_lang::{find_brace_block_end, scan_line_brace_delta};
use super::{LineSlice, OutlineSymbol, OutlineSymbolKind};

fn push_sym(
    out: &mut Vec<OutlineSymbol>,
    lines: &[LineSlice<'_>],
    start_idx: usize,
    end_idx: usize,
    kind: OutlineSymbolKind,
    name: String,
    parent: Option<String>,
    depth: usize,
) {
    out.push(OutlineSymbol {
        name,
        kind,
        signature: lines[start_idx]
            .raw
            .trim()
            .trim_end_matches('{')
            .trim()
            .to_string(),
        start_line: lines[start_idx].line_no,
        end_line: lines[end_idx].line_no,
        start_byte: lines[start_idx].start_byte,
        end_byte: lines[end_idx].end_byte,
        depth,
        parent,
    });
}

fn take_ident(s: &str) -> String {
    s.trim_start()
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .collect()
}

pub(super) fn extract_go_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_comment = false;

    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim();
        if !in_comment && depth == 0 && !t.is_empty() && !t.starts_with("//") {
            if let Some(pkg) = t.strip_prefix("package ") {
                let name = take_ident(pkg);
                if !name.is_empty() {
                    push_sym(&mut out, lines, idx, idx, OutlineSymbolKind::Module, name, None, 0);
                }
            } else if let Some(rest) = t.strip_prefix("func ") {
                let trimmed = rest.trim_start();
                if let Some(after_open) = trimmed.strip_prefix('(')
                    && let Some(close) = after_open.find(')')
                {
                    let recv = after_open[..close]
                        .split_whitespace()
                        .last()
                        .unwrap_or("")
                        .trim_start_matches('*')
                        .to_string();
                    let name = take_ident(&after_open[close + 1..]);
                    if !name.is_empty() {
                        let end = find_brace_block_end(lines, idx, depth);
                        let p = (!recv.is_empty()).then_some(recv);
                        push_sym(&mut out, lines, idx, end, OutlineSymbolKind::Method, name, p, 0);
                    }
                } else {
                    let name = take_ident(trimmed);
                    if !name.is_empty() {
                        let end = find_brace_block_end(lines, idx, depth);
                        push_sym(&mut out, lines, idx, end, OutlineSymbolKind::Function, name, None, 0);
                    }
                }
            } else if let Some(rest) = t.strip_prefix("type ") {
                let name = take_ident(rest);
                if !name.is_empty() {
                    let kind = if t.contains(" struct") {
                        OutlineSymbolKind::Struct
                    } else if t.contains(" interface") {
                        OutlineSymbolKind::Interface
                    } else {
                        OutlineSymbolKind::TypeAlias
                    };
                    let end = find_brace_block_end(lines, idx, depth);
                    push_sym(&mut out, lines, idx, end, kind, name, None, 0);
                }
            } else if let Some(rest) = t.strip_prefix("const ").or_else(|| t.strip_prefix("var ")) {
                let name = take_ident(rest);
                if !name.is_empty() && !rest.trim_start().starts_with('(') {
                    push_sym(&mut out, lines, idx, idx, OutlineSymbolKind::Constant, name, None, 0);
                }
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_comment);
        depth = (depth + delta).max(0);
    }
    out
}

pub(super) fn extract_cpp_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_comment = false;
    let mut containers: Vec<(i32, String)> = Vec::new();

    for (idx, ln) in lines.iter().enumerate() {
        while containers.last().is_some_and(|(d, _)| depth <= *d) {
            containers.pop();
        }
        let t = ln.raw.trim();
        if !in_comment && !t.is_empty() && !t.starts_with("//") && !t.starts_with('#') && depth <= 1
        {
            if let Some(rest) = t.strip_prefix("namespace ") {
                let name = take_ident(rest);
                if !name.is_empty() {
                    let end = find_brace_block_end(lines, idx, depth);
                    push_sym(&mut out, lines, idx, end, OutlineSymbolKind::Module, name.clone(), None, 0);
                    if ln.raw.contains('{') && end > idx {
                        containers.push((depth, name));
                    }
                }
            } else if let Some((kw, kind)) = [
                ("class ", OutlineSymbolKind::Class),
                ("struct ", OutlineSymbolKind::Struct),
                ("enum class ", OutlineSymbolKind::Enum),
                ("enum ", OutlineSymbolKind::Enum),
            ]
            .into_iter()
            .find(|(kw, _)| t.starts_with(kw))
            {
                let name = take_ident(&t[kw.len()..]);
                if !name.is_empty() {
                    let end = find_brace_block_end(lines, idx, depth);
                    let p = containers.last().map(|(_, c)| c.clone());
                    push_sym(&mut out, lines, idx, end, kind, name.clone(), p, containers.len());
                    if ln.raw.contains('{') && end > idx {
                        containers.push((depth, name));
                    }
                }
            } else if let Some((before_paren, _)) = t.split_once('(')
                && (t.contains('{') || t.ends_with(')') || t.contains("const"))
                && !matches!(
                    before_paren.split_whitespace().next(),
                    Some("if" | "for" | "while" | "switch" | "catch" | "return")
                )
            {
                let fn_name = before_paren
                    .split_whitespace()
                    .last()
                    .map(|w| w.trim_start_matches(['*', '&']))
                    .unwrap_or("")
                    .to_string();
                if !fn_name.is_empty()
                    && fn_name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
                {
                    let end = find_brace_block_end(lines, idx, depth);
                    let parent = containers.last().map(|(_, c)| c.clone());
                    let kind = if parent.is_some() || fn_name.contains("::") {
                        OutlineSymbolKind::Method
                    } else {
                        OutlineSymbolKind::Function
                    };
                    push_sym(&mut out, lines, idx, end, kind, fn_name, parent, containers.len());
                }
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_comment);
        depth = (depth + delta).max(0);
    }
    out
}

pub(super) fn extract_html_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim();
        for tag in ["h1", "h2", "h3", "h4", "h5", "h6", "section", "main", "nav", "header", "form", "script", "style"] {
            let pfx = format!("<{tag}");
            if let Some(after) = t.strip_prefix(&pfx)
                && after.chars().next().is_some_and(|c| c == '>' || c.is_whitespace())
            {
                let kind = if tag.starts_with('h') {
                    OutlineSymbolKind::Heading
                } else {
                    OutlineSymbolKind::Section
                };
                push_sym(&mut out, lines, idx, idx, kind, format!("<{tag}>"), None, 0);
                break;
            }
        }
    }
    out
}

pub(super) fn extract_css_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_comment = false;
    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim();
        if !in_comment && depth == 0 && t.contains('{') {
            let header = t.split('{').next().unwrap_or("").trim();
            if !header.is_empty() {
                let kind = if header.starts_with('@') {
                    OutlineSymbolKind::Section
                } else {
                    OutlineSymbolKind::Key
                };
                let end = find_brace_block_end(lines, idx, depth);
                push_sym(&mut out, lines, idx, end, kind, header.to_string(), None, 0);
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_comment);
        depth = (depth + delta).max(0);
    }
    out
}

pub(super) fn extract_sql_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    for (idx, ln) in lines.iter().enumerate() {
        let upper = ln.raw.trim().to_ascii_uppercase();
        let after_create = upper
            .strip_prefix("CREATE OR REPLACE ")
            .or_else(|| upper.strip_prefix("CREATE "));
        let Some(rest_u) = after_create else { continue };
        let offset_len = ln.raw.trim().len() - rest_u.len();
        let rest_orig = &ln.raw.trim()[offset_len..];
        for (kw, kind) in [
            ("TABLE IF NOT EXISTS ", OutlineSymbolKind::Struct),
            ("TABLE ", OutlineSymbolKind::Struct),
            ("VIEW ", OutlineSymbolKind::Struct),
            ("FUNCTION ", OutlineSymbolKind::Function),
            ("INDEX ", OutlineSymbolKind::Key),
            ("UNIQUE INDEX ", OutlineSymbolKind::Key),
        ] {
            if rest_u.starts_with(kw) {
                let name = take_ident(&rest_orig[kw.len()..]);
                if !name.is_empty() {
                    push_sym(&mut out, lines, idx, idx, kind, name, None, 0);
                }
                break;
            }
        }
    }
    out
}
