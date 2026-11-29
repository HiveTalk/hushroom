//! Multi-Language CST Injections (`anthos_syntax::cst::injections`).
//!
//! Detects embedded sub-languages inside host documents:
//! 1. Fenced code blocks in Markdown (` ```rust `, ` ```ts `, ` ```py `, ` ```json `, ` ```toml `, ` ```sh `).
//! 2. Structured JSON / TOML / SQL raw string literals in Rust (`r#"..."#`), Python (`"""..."""`),
//!    and TypeScript (`` `...` ``).

use std::ops::Range;

use crate::{tokenize, SyntaxLang, TokenKind};

use super::SyntaxTree;

/// Embedded sub-language tree parsed inside a host document byte range.
#[derive(Clone, Debug)]
pub struct LanguageInjection {
    /// Full host span (e.g., including opening/closing fence lines or string delimiters).
    pub host_byte_range: Range<usize>,
    /// Interior content byte range passed to the injected [`SyntaxLang`] parser.
    pub content_byte_range: Range<usize>,
    pub lang: SyntaxLang,
    pub tree: SyntaxTree,
}

/// Discovers and parses embedded [`LanguageInjection`]s inside `source` (`host_lang`).
pub fn extract_injections(source: &str, host_lang: SyntaxLang) -> Vec<LanguageInjection> {
    match host_lang {
        SyntaxLang::Markdown => extract_markdown_fence_injections(source),
        SyntaxLang::Html => extract_html_embedded_injections(source),
        SyntaxLang::Rust | SyntaxLang::Python | SyntaxLang::TypeScript | SyntaxLang::Go => {
            extract_raw_string_injections(source, host_lang)
        }
        _ => Vec::new(),
    }
}

fn extract_html_embedded_injections(source: &str) -> Vec<LanguageInjection> {
    let mut out = Vec::new();
    let low = source.to_ascii_lowercase();
    for (open_tag, close_tag, sub_lang) in [
        ("<script", "</script>", SyntaxLang::TypeScript),
        ("<style", "</style>", SyntaxLang::Css),
    ] {
        let mut search_from = 0usize;
        while let Some(rel_open) = low[search_from..].find(open_tag) {
            let host_start = search_from + rel_open;
            let Some(gt_rel) = source[host_start..].find('>') else { break };
            let content_start = host_start + gt_rel + 1;
            let Some(end_rel) = low[content_start..].find(close_tag) else { break };
            let content_end = content_start + end_rel;
            let host_end = content_end + close_tag.len();
            if content_end > content_start {
                let inner = &source[content_start..content_end];
                out.push(LanguageInjection {
                    host_byte_range: host_start..host_end,
                    content_byte_range: content_start..content_end,
                    lang: sub_lang,
                    tree: SyntaxTree::parse(inner, sub_lang),
                });
            }
            search_from = host_end;
        }
    }
    out.sort_by_key(|i| i.content_byte_range.start);
    out
}

fn extract_markdown_fence_injections(source: &str) -> Vec<LanguageInjection> {
    let mut injections = Vec::new();
    let mut offset = 0usize;
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = if trimmed.starts_with("```") { "```" } else { "~~~" };
            let info_tag = trimmed[3..].trim();
            let host_start = offset;
            offset += line.len();
            let content_start = offset;
            idx += 1;
            let mut content_end = content_start;
            while idx < lines.len() {
                let l = lines[idx];
                if l.trim_start().starts_with(marker) {
                    content_end = offset;
                    offset += l.len();
                    idx += 1;
                    break;
                }
                offset += l.len();
                content_end = offset;
                idx += 1;
            }
            let host_end = offset;
            if content_end > content_start
                && let Some(sub_lang) = SyntaxLang::from_fence_tag(info_tag)
                && sub_lang != SyntaxLang::Markdown
            {
                let inner = &source[content_start..content_end];
                let tree = SyntaxTree::parse(inner, sub_lang);
                injections.push(LanguageInjection {
                    host_byte_range: host_start..host_end,
                    content_byte_range: content_start..content_end,
                    lang: sub_lang,
                    tree,
                });
            }
        } else {
            offset += line.len();
            idx += 1;
        }
    }
    injections
}

fn strip_string_delimiters(lit: &str) -> Option<(usize, usize)> {
    if let Some(after_r) = lit.strip_prefix('r') {
        let hashes = after_r.bytes().take_while(|&b| b == b'#').count();
        let rest = &after_r[hashes..];
        if rest.starts_with('"') && rest.len() >= 2 + hashes {
            let open_len = 1 + hashes + 1;
            let close_len = 1 + hashes;
            if lit.len() > open_len + close_len {
                return Some((open_len, lit.len() - close_len));
            }
        }
        return None;
    }
    if (lit.starts_with("\"\"\"") && lit.ends_with("\"\"\"") && lit.len() > 6)
        || (lit.starts_with("'''") && lit.ends_with("'''") && lit.len() > 6)
    {
        return Some((3, lit.len() - 3));
    }
    if lit.starts_with('`') && lit.ends_with('`') && lit.len() > 2 && !lit.contains("${") {
        return Some((1, lit.len() - 1));
    }
    None
}

fn detect_structured_embedded_lang(inner: &str) -> Option<SyntaxLang> {
    let t = inner.trim();
    if t.len() < 8 {
        return None;
    }
    if ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
        && t.contains("\":")
    {
        return Some(SyntaxLang::Json);
    }
    if t.starts_with('[') && t.contains('\n') && t.contains(" = ") {
        return Some(SyntaxLang::Toml);
    }
    let up = t.to_ascii_uppercase();
    if (up.starts_with("SELECT ") && up.contains(" FROM "))
        || up.starts_with("CREATE TABLE ")
        || (up.starts_with("INSERT INTO ") && up.contains(" VALUES"))
    {
        return Some(SyntaxLang::Sql);
    }
    None
}

fn extract_raw_string_injections(source: &str, host_lang: SyntaxLang) -> Vec<LanguageInjection> {
    let mut out = Vec::new();
    for (range, kind) in tokenize(source, host_lang) {
        if kind != TokenKind::String {
            continue;
        }
        let lit = &source[range.clone()];
        let Some((rel_s, rel_e)) = strip_string_delimiters(lit) else {
            continue;
        };
        let inner = &lit[rel_s..rel_e];
        if let Some(sub_lang) = detect_structured_embedded_lang(inner) {
            let content_range = (range.start + rel_s)..(range.start + rel_e);
            let tree = SyntaxTree::parse(inner, sub_lang);
            out.push(LanguageInjection {
                host_byte_range: range,
                content_byte_range: content_range,
                lang: sub_lang,
                tree,
            });
        }
    }
    out
}

/// Tokenizes `source` in `host_lang` AND splices full sub-language syntax tokens into any
/// discovered [`LanguageInjection`] ranges (e.g. Rust/TS/Python/JSON inside Markdown code fences,
/// or JSON inside Rust raw strings), guaranteeing strictly sorted, non-overlapping spans.
pub fn tokenize_with_injections(
    source: &str,
    host_lang: SyntaxLang,
) -> Vec<(Range<usize>, TokenKind)> {
    let base_spans = tokenize(source, host_lang);
    let injections = extract_injections(source, host_lang);
    if injections.is_empty() {
        return base_spans;
    }

    let mut merged: Vec<(Range<usize>, TokenKind)> = Vec::with_capacity(base_spans.len() + 32);
    let mut base_idx = 0usize;

    for inj in &injections {
        let c_start = inj.content_byte_range.start;
        let c_end = inj.content_byte_range.end;

        while base_idx < base_spans.len() {
            let (ref r, k) = base_spans[base_idx];
            if r.end <= c_start {
                merged.push((r.clone(), k));
                base_idx += 1;
            } else if r.start < c_start {
                // Host span starts before injection interior (e.g. opening fence or `r#"`):
                // preserve the opening delimiter prefix!
                merged.push((r.start..c_start, k));
                if r.end <= c_end {
                    base_idx += 1;
                }
                break;
            } else {
                break;
            }
        }

        // Skip any base spans completely inside `c_start..c_end`.
        while base_idx < base_spans.len() && base_spans[base_idx].0.end <= c_end {
            base_idx += 1;
        }

        // Emit sub-language tokens shifted by `c_start`.
        let sub_src = &source[c_start..c_end];
        for (sub_r, sub_k) in tokenize(sub_src, inj.lang) {
            let abs_r = (c_start + sub_r.start)..(c_start + sub_r.end);
            if abs_r.start < abs_r.end {
                merged.push((abs_r, sub_k));
            }
        }

        // If a base span straddled `c_end` (e.g. closing `"#` or closing ` ``` `), trim its start to `c_end`.
        if base_idx < base_spans.len() && base_spans[base_idx].0.start < c_end {
            let (ref r, k) = base_spans[base_idx];
            if r.end > c_end {
                merged.push((c_end..r.end, k));
            }
            base_idx += 1;
        }
    }

    while base_idx < base_spans.len() {
        merged.push(base_spans[base_idx].clone());
        base_idx += 1;
    }

    merged
}
