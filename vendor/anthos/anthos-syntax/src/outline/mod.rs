//! Structural AST & Symbol Outline Extractor (`anthos_syntax::outline`).
//!
//! Produces nested 1-based `start_line..=end_line` and `start_byte..end_byte` spans across
//! Rust, TypeScript/JS, Python, Markdown, TOML, JSON, and Shell without external C dependencies.

mod brace_lang;
mod polyglot_outline;

use std::fmt::Write as _;

use crate::SyntaxLang;
use brace_lang::{extract_json_outline, extract_rust_outline, extract_ts_outline};
use polyglot_outline::{
    extract_cpp_outline, extract_css_outline, extract_go_outline, extract_html_outline,
    extract_sql_outline,
};

/// Structural symbol category emitted by [`extract_symbol_outline`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutlineSymbolKind {
    Function,
    Method,
    Struct,
    Enum,
    Trait,
    Impl,
    Module,
    Class,
    Interface,
    TypeAlias,
    Constant,
    Heading,
    Section,
    Key,
}

impl OutlineSymbolKind {
    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Function => "fn",
            Self::Method => "mt",
            Self::Struct => "st",
            Self::Enum => "en",
            Self::Trait => "tr",
            Self::Impl => "im",
            Self::Module => "md",
            Self::Class => "cl",
            Self::Interface => "if",
            Self::TypeAlias => "ty",
            Self::Constant => "ct",
            Self::Heading => "h#",
            Self::Section => "sc",
            Self::Key => "ky",
        }
    }
}

/// Structural AST symbol span inside a source buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineSymbol {
    pub name: String,
    pub kind: OutlineSymbolKind,
    pub signature: String,
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
    pub depth: usize,
    pub parent: Option<String>,
}

pub(crate) struct LineSlice<'a> {
    pub line_no: u32,
    pub start_byte: usize,
    pub end_byte: usize,
    pub raw: &'a str,
}

pub(crate) fn collect_lines(source: &str) -> Vec<LineSlice<'_>> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for (idx, raw_inc) in source.split_inclusive('\n').enumerate() {
        let end = offset + raw_inc.len();
        let trimmed_nl = raw_inc.trim_end_matches(['\r', '\n']);
        lines.push(LineSlice {
            line_no: (idx as u32) + 1,
            start_byte: offset,
            end_byte: end,
            raw: trimmed_nl,
        });
        offset = end;
    }
    if lines.is_empty() && !source.is_empty() {
        lines.push(LineSlice {
            line_no: 1,
            start_byte: 0,
            end_byte: source.len(),
            raw: source,
        });
    }
    lines
}

/// Extracts nested structural symbols with `start_line..=end_line` and byte spans for `lang`.
pub fn extract_symbol_outline(source: &str, lang: SyntaxLang) -> Vec<OutlineSymbol> {
    if source.is_empty() {
        return Vec::new();
    }
    let lines = collect_lines(source);
    match lang {
        SyntaxLang::Rust => extract_rust_outline(&lines),
        SyntaxLang::TypeScript => extract_ts_outline(&lines),
        SyntaxLang::Python => extract_python_outline(&lines),
        SyntaxLang::Markdown => extract_markdown_outline(&lines),
        SyntaxLang::Toml => extract_toml_outline(&lines),
        SyntaxLang::Json => extract_json_outline(&lines),
        SyntaxLang::Shell => extract_shell_outline(&lines),
        SyntaxLang::Go => extract_go_outline(&lines),
        SyntaxLang::Cpp => extract_cpp_outline(&lines),
        SyntaxLang::Html => extract_html_outline(&lines),
        SyntaxLang::Css => extract_css_outline(&lines),
        SyntaxLang::Sql => extract_sql_outline(&lines),
        SyntaxLang::PlainText => Vec::new(),
    }
}

/// Formats a compact structural outline header for LLM `read` / `symbols` tool responses.
pub fn format_symbol_outline(rel_path: &str, total_lines: u32, symbols: &[OutlineSymbol]) -> String {
    if symbols.is_empty() {
        return format!(
            "# Structural Outline: `{rel_path}` ({total_lines} lines, 0 top-level symbols)"
        );
    }
    let mut out = format!(
        "# Structural Outline: `{rel_path}` ({total_lines} lines, {} symbols)\n",
        symbols.len()
    );
    for sym in symbols {
        let indent = "  ".repeat(sym.depth + 1);
        let range_lbl = if sym.start_line == sym.end_line {
            format!("L{}", sym.start_line)
        } else {
            format!("L{}-L{}", sym.start_line, sym.end_line)
        };
        let _ = writeln!(
            out,
            "{indent}[{}] {} ({range_lbl}) — {}",
            sym.kind.short_tag(),
            sym.name,
            sym.signature
        );
    }
    out.trim_end().to_string()
}

fn extract_python_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut raw_defs: Vec<(usize, usize, OutlineSymbolKind, String, String)> = Vec::new();
    for (idx, ln) in lines.iter().enumerate() {
        let trimmed = ln.raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = ln.raw.len() - trimmed.len();
        let (kind_base, rest) = if let Some(r) = trimmed.strip_prefix("async def ") {
            (OutlineSymbolKind::Function, r)
        } else if let Some(r) = trimmed.strip_prefix("def ") {
            (OutlineSymbolKind::Function, r)
        } else if let Some(r) = trimmed.strip_prefix("class ") {
            (OutlineSymbolKind::Class, r)
        } else {
            continue;
        };
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let sig = trimmed.trim_end_matches(':').trim().to_string();
        raw_defs.push((idx, indent, kind_base, name, sig));
    }

    let mut symbols = Vec::with_capacity(raw_defs.len());
    for (pos, (line_idx, indent, base_kind, name, sig)) in raw_defs.iter().enumerate() {
        let mut end_idx = lines.len().saturating_sub(1);
        for k in (*line_idx + 1)..lines.len() {
            let t = lines[k].raw.trim_start();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let k_indent = lines[k].raw.len() - t.len();
            if k_indent <= *indent {
                end_idx = k.saturating_sub(1);
                break;
            }
        }
        while end_idx > *line_idx && lines[end_idx].raw.trim().is_empty() {
            end_idx -= 1;
        }
        let parent_cls = raw_defs[..pos]
            .iter()
            .rev()
            .find(|(p_idx, p_ind, p_kind, _, _)| {
                *p_ind < *indent && *p_kind == OutlineSymbolKind::Class && *p_idx < *line_idx
            });
        let (kind, depth, parent) = match parent_cls {
            Some((_, _, _, cls_name, _)) if *base_kind == OutlineSymbolKind::Function => {
                (OutlineSymbolKind::Method, 1, Some(cls_name.clone()))
            }
            Some((_, _, _, cls_name, _)) => (*base_kind, 1, Some(cls_name.clone())),
            None => (*base_kind, 0, None),
        };
        symbols.push(OutlineSymbol {
            name: name.clone(),
            kind,
            signature: sig.clone(),
            start_line: lines[*line_idx].line_no,
            end_line: lines[end_idx].line_no,
            start_byte: lines[*line_idx].start_byte,
            end_byte: lines[end_idx].end_byte,
            depth,
            parent,
        });
    }
    symbols
}

fn extract_markdown_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut headings: Vec<(usize, usize, String)> = Vec::new();
    let mut in_fence = false;
    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || !t.starts_with('#') {
            continue;
        }
        let hashes = t.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && t.get(hashes..).is_some_and(|r| r.starts_with(' ')) {
            let title = t[hashes..].trim().to_string();
            if !title.is_empty() {
                headings.push((idx, hashes, title));
            }
        }
    }
    let mut out = Vec::with_capacity(headings.len());
    for (i, (line_idx, level, title)) in headings.iter().enumerate() {
        let end_idx = headings[i + 1..]
            .iter()
            .find(|(_, next_lvl, _)| *next_lvl <= *level)
            .map(|(nxt_idx, _, _)| nxt_idx.saturating_sub(1))
            .unwrap_or_else(|| lines.len().saturating_sub(1));
        out.push(OutlineSymbol {
            name: title.clone(),
            kind: OutlineSymbolKind::Heading,
            signature: format!("{} {title}", "#".repeat(*level)),
            start_line: lines[*line_idx].line_no,
            end_line: lines[end_idx].line_no,
            start_byte: lines[*line_idx].start_byte,
            end_byte: lines[end_idx].end_byte,
            depth: level.saturating_sub(1),
            parent: None,
        });
    }
    out
}

fn extract_toml_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut secs: Vec<(usize, String, String)> = Vec::new();
    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let name = t.trim_matches(['[', ']']).trim().to_string();
            if !name.is_empty() {
                secs.push((idx, name, t.to_string()));
            }
        }
    }
    let mut out = Vec::with_capacity(secs.len());
    for (i, (line_idx, name, sig)) in secs.iter().enumerate() {
        let end_idx = secs
            .get(i + 1)
            .map(|(nxt, _, _)| nxt.saturating_sub(1))
            .unwrap_or_else(|| lines.len().saturating_sub(1));
        out.push(OutlineSymbol {
            name: name.clone(),
            kind: OutlineSymbolKind::Section,
            signature: sig.clone(),
            start_line: lines[*line_idx].line_no,
            end_line: lines[end_idx].line_no,
            start_byte: lines[*line_idx].start_byte,
            end_byte: lines[end_idx].end_byte,
            depth: 0,
            parent: None,
        });
    }
    out
}

fn extract_shell_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    for ln in lines {
        let t = ln.raw.trim();
        if t.starts_with('#') || t.is_empty() {
            continue;
        }
        let fn_name = if let Some(rest) = t.strip_prefix("function ") {
            rest.split(['(', '{', ' ']).next().map(str::trim)
        } else if let Some(before_parens) = t.split_once("()") {
            let cand = before_parens.0.trim();
            (!cand.is_empty() && cand.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-'))
                .then_some(cand)
        } else {
            None
        };
        if let Some(name) = fn_name.filter(|n| !n.is_empty()) {
            out.push(OutlineSymbol {
                name: name.to_string(),
                kind: OutlineSymbolKind::Function,
                signature: t.trim_end_matches('{').trim().to_string(),
                start_line: ln.line_no,
                end_line: ln.line_no,
                start_byte: ln.start_byte,
                end_byte: ln.end_byte,
                depth: 0,
                parent: None,
            });
        }
    }
    out
}
