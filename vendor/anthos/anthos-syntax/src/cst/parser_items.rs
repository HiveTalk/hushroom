//! Markdown CST section/fence builder and nested `impl`/`class` method CST assembly.

use std::sync::Arc;

use crate::outline::{OutlineSymbol, OutlineSymbolKind};
use crate::SyntaxLang;

use super::parser::{build_lossless_leaves, fold_delimited_elements};
use super::{CstKind, GreenElement, GreenNode, GreenToken};

pub(super) fn map_symbol_kind(kind: OutlineSymbolKind) -> CstKind {
    match kind {
        OutlineSymbolKind::Function => CstKind::FnItem,
        OutlineSymbolKind::Method => CstKind::MethodItem,
        OutlineSymbolKind::Struct => CstKind::StructItem,
        OutlineSymbolKind::Enum => CstKind::EnumItem,
        OutlineSymbolKind::Trait => CstKind::TraitItem,
        OutlineSymbolKind::Impl => CstKind::ImplItem,
        OutlineSymbolKind::Module => CstKind::ModuleItem,
        OutlineSymbolKind::Class => CstKind::ClassItem,
        OutlineSymbolKind::Interface => CstKind::InterfaceItem,
        OutlineSymbolKind::TypeAlias => CstKind::TypeAliasItem,
        OutlineSymbolKind::Constant | OutlineSymbolKind::Key => CstKind::ConstItem,
        OutlineSymbolKind::Heading => CstKind::HeadingSection,
        OutlineSymbolKind::Section => CstKind::TomlTable,
    }
}

pub(super) fn parse_markdown_cst(source: &str) -> Vec<GreenElement> {
    let mut elems = Vec::new();
    let mut offset = 0usize;
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence_marker = if trimmed.starts_with("```") { "```" } else { "~~~" };
            let tag = trimmed[3..].trim().to_string();
            let start_b = offset;
            offset += line.len();
            idx += 1;
            let mut closed = false;
            while idx < lines.len() {
                let l = lines[idx];
                offset += l.len();
                idx += 1;
                if l.trim_start().starts_with(fence_marker) {
                    closed = true;
                    break;
                }
            }
            let block_src = &source[start_b..offset];
            let leaves = build_lossless_leaves(block_src, SyntaxLang::Markdown);
            let toks: Vec<GreenElement> = leaves
                .iter()
                .map(|lf| {
                    GreenElement::Token(GreenToken::new(lf.kind, &block_src[lf.start..lf.end]))
                })
                .collect();
            let kind = if closed {
                CstKind::CodeFenceBlock
            } else {
                CstKind::ErrorNode
            };
            let lbl = (!tag.is_empty()).then(|| Arc::from(tag.as_str()));
            elems.push(GreenElement::Node(GreenNode::new(kind, lbl, toks)));
        } else {
            let end_b = offset + line.len();
            let line_src = &source[offset..end_b];
            let leaves = build_lossless_leaves(line_src, SyntaxLang::Markdown);
            let toks: Vec<GreenElement> = leaves
                .iter()
                .map(|lf| {
                    GreenElement::Token(GreenToken::new(lf.kind, &line_src[lf.start..lf.end]))
                })
                .collect();
            if trimmed.starts_with('#') {
                let title = trimmed.trim_start_matches('#').trim();
                let lbl = (!title.is_empty()).then(|| Arc::from(title));
                elems.push(GreenElement::Node(GreenNode::new(
                    CstKind::HeadingSection,
                    lbl,
                    toks,
                )));
            } else {
                elems.extend(toks);
            }
            offset = end_b;
            idx += 1;
        }
    }
    elems
}

pub(super) fn build_item_node(
    item_src: &str,
    item_abs_start: usize,
    sym: &OutlineSymbol,
    nested_methods: &[&OutlineSymbol],
    lang: SyntaxLang,
) -> Arc<GreenNode> {
    let cst_kind = map_symbol_kind(sym.kind);
    let label = Some(Arc::from(sym.name.as_str()));

    if nested_methods.is_empty() {
        let leaves = build_lossless_leaves(item_src, lang);
        let elems = fold_delimited_elements(item_src, &leaves, lang);
        return GreenNode::new(cst_kind, label, elems);
    }

    let mut sub_elems = Vec::new();
    let mut rel_cursor = 0usize;
    for m in nested_methods {
        let m_start = m
            .start_byte
            .saturating_sub(item_abs_start)
            .clamp(rel_cursor, item_src.len());
        let m_end = m
            .end_byte
            .saturating_sub(item_abs_start)
            .clamp(m_start, item_src.len());
        if m_start > rel_cursor {
            let pre = &item_src[rel_cursor..m_start];
            let pre_leaves = build_lossless_leaves(pre, lang);
            sub_elems.extend(pre_leaves.iter().map(|lf| {
                GreenElement::Token(GreenToken::new(lf.kind, &pre[lf.start..lf.end]))
            }));
        }
        if m_end > m_start {
            let m_src = &item_src[m_start..m_end];
            let m_leaves = build_lossless_leaves(m_src, lang);
            let m_body = fold_delimited_elements(m_src, &m_leaves, lang);
            let m_node = GreenNode::new(
                map_symbol_kind(m.kind),
                Some(Arc::from(m.name.as_str())),
                m_body,
            );
            sub_elems.push(GreenElement::Node(m_node));
            rel_cursor = m_end;
        }
    }
    if rel_cursor < item_src.len() {
        let post = &item_src[rel_cursor..];
        let post_leaves = build_lossless_leaves(post, lang);
        sub_elems.extend(post_leaves.iter().map(|lf| {
            GreenElement::Token(GreenToken::new(lf.kind, &post[lf.start..lf.end]))
        }));
    }
    GreenNode::new(cst_kind, label, sub_elems)
}
