//! CST Text-Object Selection (`af`/`if`/`ac`) & `$METAVAR` Structural Search/Replace
//! (`anthos_syntax::cst::structural_search`).

use std::collections::BTreeMap;
use std::ops::Range;

use super::queries::enclosing_nodes_at_offset;
use super::{CstKind, GreenElement, GreenNode, SyntaxTree};

/// Syntax-aware text-object targets modeled on tree-sitter / Vim text objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextObjectKind {
    AroundFunction,
    InsideFunction,
    AroundClass,
    InsideClass,
    AroundCall,
    InsideCall,
    AroundBlock,
    InsideBlock,
    AroundMatchArm,
}

/// Computes the byte range for `kind` enclosing `byte_offset` inside `tree`.
pub fn select_text_object(
    tree: &SyntaxTree,
    byte_offset: usize,
    kind: TextObjectKind,
) -> Option<Range<usize>> {
    let chain = enclosing_nodes_at_offset(tree, byte_offset);
    for span in &chain {
        let matches_target = match kind {
            TextObjectKind::AroundFunction | TextObjectKind::InsideFunction => {
                matches!(span.kind, CstKind::FnItem | CstKind::MethodItem | CstKind::ClosureExpr)
            }
            TextObjectKind::AroundClass | TextObjectKind::InsideClass => matches!(
                span.kind,
                CstKind::StructItem
                    | CstKind::EnumItem
                    | CstKind::TraitItem
                    | CstKind::ImplItem
                    | CstKind::ClassItem
                    | CstKind::InterfaceItem
            ),
            TextObjectKind::AroundCall | TextObjectKind::InsideCall => {
                matches!(span.kind, CstKind::CallExpr | CstKind::MacroInvokeExpr)
            }
            TextObjectKind::AroundBlock | TextObjectKind::InsideBlock => {
                span.kind == CstKind::Block
            }
            TextObjectKind::AroundMatchArm => span.kind == CstKind::MatchArm,
        };
        if !matches_target {
            continue;
        }
        let is_inside = matches!(
            kind,
            TextObjectKind::InsideFunction
                | TextObjectKind::InsideClass
                | TextObjectKind::InsideCall
                | TextObjectKind::InsideBlock
        );
        if !is_inside {
            return Some(span.byte_range.clone());
        }
        if let Some(node) = find_node_exact(tree.root(), 0, &span.byte_range, span.kind) {
            return interior_body_range(node, span.byte_range.start, kind)
                .or_else(|| Some(span.byte_range.clone()));
        }
        return Some(span.byte_range.clone());
    }
    None
}

fn find_node_exact<'a>(
    node: &'a GreenNode,
    node_start: usize,
    target: &Range<usize>,
    expected_kind: CstKind,
) -> Option<&'a GreenNode> {
    let end = node_start + node.byte_len;
    if node.kind == expected_kind && node_start == target.start && end == target.end {
        return Some(node);
    }
    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        let c_end = cursor + len;
        if target.start >= cursor
            && target.end <= c_end
            && let GreenElement::Node(child_node) = child
            && let Some(found) = find_node_exact(child_node, cursor, target, expected_kind)
        {
            return Some(found);
        }
        cursor = c_end;
    }
    None
}

fn interior_body_range(
    node: &GreenNode,
    node_start: usize,
    kind: TextObjectKind,
) -> Option<Range<usize>> {
    if kind == TextObjectKind::InsideBlock {
        return strip_outer_delims(node, node_start);
    }
    let target_child = match kind {
        TextObjectKind::InsideCall => {
            [CstKind::ParenList, CstKind::BracketList, CstKind::Block].as_slice()
        }
        _ => [CstKind::Block].as_slice(),
    };
    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        if let GreenElement::Node(cn) = child
            && target_child.contains(&cn.kind)
        {
            return strip_outer_delims(cn, cursor);
        }
        cursor += len;
    }
    None
}

fn strip_outer_delims(node: &GreenNode, node_start: usize) -> Option<Range<usize>> {
    if node.children.len() < 2 {
        return None;
    }
    let first_len = node.children.first()?.byte_len();
    let last_len = node.children.last()?.byte_len();
    let inner_start = node_start + first_len;
    let inner_end = (node_start + node.byte_len).saturating_sub(last_len);
    (inner_end >= inner_start).then_some(inner_start..inner_end)
}

/// A structural `$METAVAR` pattern match over a CST subtree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructuralMatch {
    pub byte_range: Range<usize>,
    pub node_kind: CstKind,
    pub captures: BTreeMap<String, String>,
}

#[derive(Debug)]
enum PatternAtom {
    Literal(String),
    MetaVar(String),
}

fn parse_pattern_atoms(pattern: &str) -> Vec<PatternAtom> {
    let mut atoms = Vec::new();
    let mut lit = String::new();
    let bytes = pattern.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$'
            && i + 1 < bytes.len()
            && (bytes[i + 1].is_ascii_uppercase() || bytes[i + 1] == b'_')
        {
            if !lit.is_empty() {
                atoms.push(PatternAtom::Literal(std::mem::take(&mut lit)));
            }
            let start = i + 1;
            i += 2;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            atoms.push(PatternAtom::MetaVar(pattern[start..i].to_string()));
        } else {
            let ch = pattern[i..].chars().next().unwrap_or(' ');
            lit.push(ch);
            i += ch.len_utf8();
        }
    }
    if !lit.is_empty() {
        atoms.push(PatternAtom::Literal(lit));
    }
    atoms
}

fn match_balanced_slice(text: &str, atoms: &[PatternAtom]) -> Option<BTreeMap<String, String>> {
    let mut captures = BTreeMap::new();
    if match_atoms_rec(text.trim(), atoms, &mut captures) {
        Some(captures)
    } else {
        None
    }
}

fn is_balanced_delimiters(s: &str) -> bool {
    let mut stack = Vec::new();
    let mut in_str = false;
    let mut prev_esc = false;
    for ch in s.chars() {
        if in_str {
            if ch == '"' && !prev_esc {
                in_str = false;
            }
            prev_esc = ch == '\\' && !prev_esc;
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' => stack.push(')'),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ')' | ']' | '}' => {
                if stack.pop() != Some(ch) {
                    return false;
                }
            }
            _ => {}
        }
    }
    !in_str && stack.is_empty()
}

fn match_atoms_rec(
    rem: &str,
    atoms: &[PatternAtom],
    captures: &mut BTreeMap<String, String>,
) -> bool {
    let Some((first, rest)) = atoms.split_first() else {
        return rem.trim().is_empty();
    };
    match first {
        PatternAtom::Literal(lit) => {
            let lit_t = lit.trim();
            let rem_t = rem.trim_start();
            if lit_t.is_empty() {
                return match_atoms_rec(rem_t, rest, captures);
            }
            let Some(after) = rem_t.strip_prefix(lit_t) else {
                return false;
            };
            match_atoms_rec(after, rest, captures)
        }
        PatternAtom::MetaVar(var) => {
            let rem_t = rem.trim_start();
            if rest.is_empty() {
                let val = rem_t.trim_end();
                if val.is_empty() || !is_balanced_delimiters(val) {
                    return false;
                }
                if let Some(prev) = captures.get(var) {
                    return prev == val;
                }
                captures.insert(var.clone(), val.to_string());
                return true;
            }
            for (idx, _) in rem_t.char_indices().skip(1) {
                let candidate = rem_t[..idx].trim_end();
                if candidate.is_empty() || !is_balanced_delimiters(candidate) {
                    continue;
                }
                let mut trial = captures.clone();
                if let Some(prev) = trial.get(var) {
                    if prev != candidate {
                        continue;
                    }
                } else {
                    trial.insert(var.clone(), candidate.to_string());
                }
                if match_atoms_rec(&rem_t[idx..], rest, &mut trial) {
                    *captures = trial;
                    return true;
                }
            }
            false
        }
    }
}

/// Finds all CST subtrees matching `pattern` (with `$UPPER_VAR` balanced metavariable captures).
pub fn find_structural_matches(
    tree: &SyntaxTree,
    source: &str,
    pattern: &str,
) -> Vec<StructuralMatch> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let atoms = parse_pattern_atoms(trimmed);
    let mut matches = Vec::new();
    walk_cst_matches(tree.root(), 0, source, &atoms, &mut matches);
    matches
}

fn walk_cst_matches(
    node: &GreenNode,
    node_start: usize,
    source: &str,
    atoms: &[PatternAtom],
    out: &mut Vec<StructuralMatch>,
) {
    let node_end = node_start + node.byte_len;
    if node.kind != CstKind::SourceFile
        && node.kind != CstKind::ErrorNode
        && let Some(slice) = source.get(node_start..node_end)
        && let Some(captures) = match_balanced_slice(slice, atoms)
    {
        out.push(StructuralMatch {
            byte_range: node_start..node_end,
            node_kind: node.kind,
            captures,
        });
        return;
    }
    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        if let GreenElement::Node(cn) = child {
            walk_cst_matches(cn, cursor, source, atoms, out);
        }
        cursor += len;
    }
}

/// Rewrites all non-overlapping CST structural matches of `pattern` using `template` (`$VAR`).
pub fn replace_structural_matches(
    tree: &SyntaxTree,
    source: &str,
    pattern: &str,
    template: &str,
) -> (String, usize) {
    let hits = find_structural_matches(tree, source, pattern);
    if hits.is_empty() {
        return (source.to_string(), 0);
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    let mut count = 0usize;
    for m in hits {
        if m.byte_range.start < cursor {
            continue;
        }
        out.push_str(&source[cursor..m.byte_range.start]);
        let mut rendered = template.to_string();
        for (k, v) in &m.captures {
            rendered = rendered.replace(&format!("${k}"), v);
        }
        out.push_str(&rendered);
        cursor = m.byte_range.end;
        count += 1;
    }
    out.push_str(&source[cursor..]);
    (out, count)
}
