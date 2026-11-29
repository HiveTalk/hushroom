//! Lossless gap-filling tokeniser + error-recovering structural CST parser (`anthos_syntax::cst::parser`).

use std::sync::Arc;

use crate::outline::{extract_symbol_outline, OutlineSymbol};
use crate::{tokenize, SyntaxLang, TokenKind};

use super::expr_parser::enrich_expression_nodes;
use super::parser_items::{build_item_node, parse_markdown_cst};
use super::{CstKind, GreenElement, GreenNode, GreenToken};

#[derive(Clone, Debug)]
pub(super) struct RawLeaf {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: CstKind,
}

/// Partitions `source[0..source.len()]` into a gapless, lossless stream of [`RawLeaf`] items
/// covering every single byte cleanly on UTF-8 boundaries.
pub(super) fn build_lossless_leaves(source: &str, lang: SyntaxLang) -> Vec<RawLeaf> {
    if source.is_empty() {
        return Vec::new();
    }
    let lex_spans = tokenize(source, lang);
    let mut leaves = Vec::with_capacity(lex_spans.len() * 2 + 4);
    let mut cursor = 0usize;

    for (range, tok_kind) in lex_spans {
        if range.start > cursor {
            push_unhighlighted_slice(source, cursor, range.start, &mut leaves);
        }
        if range.end > range.start && range.start >= cursor {
            leaves.push(RawLeaf {
                start: range.start,
                end: range.end,
                kind: CstKind::LexToken(tok_kind),
            });
            cursor = range.end;
        }
    }
    if cursor < source.len() {
        push_unhighlighted_slice(source, cursor, source.len(), &mut leaves);
    }
    leaves
}

fn push_unhighlighted_slice(source: &str, start: usize, end: usize, out: &mut Vec<RawLeaf>) {
    let slice = &source[start..end];
    let mut rel_idx = 0usize;
    let bytes = slice.as_bytes();
    while rel_idx < bytes.len() {
        let b = bytes[rel_idx];
        if b.is_ascii_whitespace() {
            let s = rel_idx;
            rel_idx += 1;
            while rel_idx < bytes.len() && bytes[rel_idx].is_ascii_whitespace() {
                rel_idx += 1;
            }
            out.push(RawLeaf {
                start: start + s,
                end: start + rel_idx,
                kind: CstKind::Trivia,
            });
        } else if matches!(b, b'{' | b'}' | b'(' | b')' | b'[' | b']' | b';' | b',') {
            out.push(RawLeaf {
                start: start + rel_idx,
                end: start + rel_idx + 1,
                kind: CstKind::Punctuation,
            });
            rel_idx += 1;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let s = rel_idx;
            rel_idx += 1;
            while rel_idx < bytes.len()
                && (bytes[rel_idx].is_ascii_alphanumeric() || bytes[rel_idx] == b'_')
            {
                rel_idx += 1;
            }
            out.push(RawLeaf {
                start: start + s,
                end: start + rel_idx,
                kind: CstKind::Identifier,
            });
        } else {
            let ch_len = slice[rel_idx..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            out.push(RawLeaf {
                start: start + rel_idx,
                end: start + rel_idx + ch_len,
                kind: CstKind::Punctuation,
            });
            rel_idx += ch_len;
        }
    }
}

fn has_unclosed_string_or_comment(source: &str, leaf: &RawLeaf, lang: SyntaxLang) -> bool {
    let text = &source[leaf.start..leaf.end];
    match leaf.kind {
        CstKind::LexToken(TokenKind::Comment)
            if matches!(
                lang,
                SyntaxLang::Rust
                    | SyntaxLang::TypeScript
                    | SyntaxLang::Json
                    | SyntaxLang::Go
                    | SyntaxLang::Cpp
                    | SyntaxLang::Css
                    | SyntaxLang::Sql
            ) && text.starts_with("/*") =>
        {
            !text.ends_with("*/") || text.len() < 4
        }
        CstKind::LexToken(TokenKind::String) => {
            if text.starts_with("\"\"\"") {
                text.len() < 6 || !text.ends_with("\"\"\"")
            } else if text.starts_with("'''") {
                text.len() < 6 || !text.ends_with("'''")
            } else if text.starts_with('"') {
                text.len() < 2 || !text.ends_with('"')
            } else if text.starts_with('`') && matches!(lang, SyntaxLang::TypeScript | SyntaxLang::Go) {
                text.len() < 2 || !text.ends_with('`')
            } else {
                false
            }
        }
        _ => false,
    }
}

fn opener_to_group(open: u8) -> (CstKind, u8) {
    match open {
        b'{' => (CstKind::Block, b'}'),
        b'(' => (CstKind::ParenList, b')'),
        _ => (CstKind::BracketList, b']'),
    }
}

/// Folds a slice of [`RawLeaf`] items into balanced `Block` / `ParenList` / `BracketList`
/// [`GreenElement`]s, wrapping unmatched closing or unclosed opening delimiters in `ErrorNode`!
pub(super) fn fold_delimited_elements(
    source: &str,
    leaves: &[RawLeaf],
    lang: SyntaxLang,
) -> Vec<GreenElement> {
    let mut stack: Vec<(CstKind, u8, Vec<GreenElement>)> = Vec::new();
    let mut root_elems: Vec<GreenElement> = Vec::new();

    for leaf in leaves {
        let slice = &source[leaf.start..leaf.end];
        let is_punct = matches!(
            leaf.kind,
            CstKind::Punctuation | CstKind::LexToken(TokenKind::Operator)
        );
        let single = (slice.len() == 1 && is_punct).then(|| slice.as_bytes()[0]);

        if matches!(single, Some(b'{' | b'(' | b'['))
            && !matches!(lang, SyntaxLang::Markdown | SyntaxLang::PlainText)
        {
            let b = single.unwrap();
            let (grp_kind, expected_close) = opener_to_group(b);
            let open_tok = GreenElement::Token(GreenToken::new(leaf.kind, slice));
            stack.push((grp_kind, expected_close, vec![open_tok]));
            continue;
        }

        if matches!(single, Some(b'}' | b')' | b']'))
            && !matches!(lang, SyntaxLang::Markdown | SyntaxLang::PlainText)
        {
            let close_b = single.unwrap();
            let close_tok = GreenElement::Token(GreenToken::new(leaf.kind, slice));
            if let Some(match_pos) = stack.iter().rposition(|(_, exp, _)| *exp == close_b) {
                while stack.len() > match_pos + 1 {
                    let (_, _, unclosed_children) = stack.pop().unwrap();
                    let err_node = GreenNode::new(CstKind::ErrorNode, None, unclosed_children);
                    push_to_top(&mut stack, &mut root_elems, GreenElement::Node(err_node));
                }
                let (grp_kind, _, mut grp_children) = stack.pop().unwrap();
                grp_children.push(close_tok);
                let enriched_grp = enrich_inner_group_elements(grp_children, lang);
                let node = GreenNode::new(grp_kind, None, enriched_grp);
                push_to_top(&mut stack, &mut root_elems, GreenElement::Node(node));
            } else {
                let err = GreenNode::new(CstKind::ErrorNode, None, vec![close_tok]);
                push_to_top(&mut stack, &mut root_elems, GreenElement::Node(err));
            }
            continue;
        }

        let elem = if has_unclosed_string_or_comment(source, leaf, lang) {
            GreenElement::Node(GreenNode::new(
                CstKind::ErrorNode,
                None,
                vec![GreenElement::Token(GreenToken::new(leaf.kind, slice))],
            ))
        } else {
            GreenElement::Token(GreenToken::new(leaf.kind, slice))
        };
        push_to_top(&mut stack, &mut root_elems, elem);
    }

    while let Some((_, _, unclosed_children)) = stack.pop() {
        let err_node = GreenNode::new(CstKind::ErrorNode, None, unclosed_children);
        push_to_top(&mut stack, &mut root_elems, GreenElement::Node(err_node));
    }

    enrich_expression_nodes(root_elems, lang)
}

fn enrich_inner_group_elements(
    mut grp_children: Vec<GreenElement>,
    lang: SyntaxLang,
) -> Vec<GreenElement> {
    if grp_children.len() <= 2 {
        return grp_children;
    }
    let close = grp_children.pop().unwrap();
    let open = grp_children.remove(0);
    let enriched_mid = enrich_expression_nodes(grp_children, lang);
    let mut out = Vec::with_capacity(enriched_mid.len() + 2);
    out.push(open);
    out.extend(enriched_mid);
    out.push(close);
    out
}

fn push_to_top(
    stack: &mut [(CstKind, u8, Vec<GreenElement>)],
    root: &mut Vec<GreenElement>,
    elem: GreenElement,
) {
    if let Some((_, _, top_children)) = stack.last_mut() {
        top_children.push(elem);
    } else {
        root.push(elem);
    }
}

/// Parses an arbitrary source slice into top-level CST [`GreenElement`]s losslessly.
pub(super) fn parse_slice_elements(source: &str, lang: SyntaxLang) -> Vec<GreenElement> {
    if source.is_empty() {
        return Vec::new();
    }
    if lang == SyntaxLang::PlainText {
        let leaves = build_lossless_leaves(source, lang);
        return leaves
            .iter()
            .map(|lf| GreenElement::Token(GreenToken::new(lf.kind, &source[lf.start..lf.end])))
            .collect();
    }
    if lang == SyntaxLang::Markdown {
        return parse_markdown_cst(source);
    }
    if matches!(lang, SyntaxLang::Json | SyntaxLang::Shell) {
        let leaves = build_lossless_leaves(source, lang);
        return fold_delimited_elements(source, &leaves, lang);
    }

    let symbols = extract_symbol_outline(source, lang);
    let top_syms: Vec<&OutlineSymbol> = symbols.iter().filter(|s| s.depth == 0).collect();
    if top_syms.is_empty() {
        let leaves = build_lossless_leaves(source, lang);
        return fold_delimited_elements(source, &leaves, lang);
    }

    let mut children = Vec::with_capacity(top_syms.len() * 2 + 2);
    let mut cursor = 0usize;

    for sym in top_syms {
        let s_start = sym.start_byte.clamp(cursor, source.len());
        let s_end = sym.end_byte.clamp(s_start, source.len());
        if s_start > cursor {
            let gap = &source[cursor..s_start];
            let gap_leaves = build_lossless_leaves(gap, lang);
            children.extend(fold_delimited_elements(gap, &gap_leaves, lang));
        }
        if s_end > s_start {
            let item_src = &source[s_start..s_end];
            let nested: Vec<&OutlineSymbol> = symbols
                .iter()
                .filter(|child| {
                    child.depth == 1 && child.start_byte >= s_start && child.end_byte <= s_end
                })
                .collect();
            let item_node = build_item_node(item_src, s_start, sym, &nested, lang);
            children.push(GreenElement::Node(item_node));
            cursor = s_end;
        }
    }

    if cursor < source.len() {
        let tail = &source[cursor..];
        let tail_leaves = build_lossless_leaves(tail, lang);
        children.extend(fold_delimited_elements(tail, &tail_leaves, lang));
    }
    children
}

pub(super) fn parse_source_lossless(source: &str, lang: SyntaxLang) -> Arc<GreenNode> {
    let children = parse_slice_elements(source, lang);
    GreenNode::new(CstKind::SourceFile, None, children)
}
