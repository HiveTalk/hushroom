//! Structural CST Node Queries & Smart Selection Expansion (`anthos_syntax::cst::queries`).

use std::ops::Range;

use super::{CstKind, GreenElement, GreenNode, SyntaxNodeSpan, SyntaxTree};

/// Returns all enclosing CST nodes containing `byte_offset`, ordered **innermost -> outermost**
/// (ending at `CstKind::SourceFile`).
pub fn enclosing_nodes_at_offset(tree: &SyntaxTree, byte_offset: usize) -> Vec<SyntaxNodeSpan> {
    let clamped = byte_offset.min(tree.byte_len());
    let mut chain = Vec::new();
    collect_enclosing(tree.root(), 0, clamped, 0, &mut chain);
    chain.reverse();
    chain
}

fn collect_enclosing(
    node: &GreenNode,
    node_start: usize,
    target_offset: usize,
    depth: usize,
    out: &mut Vec<SyntaxNodeSpan>,
) {
    let node_end = node_start + node.byte_len;
    if target_offset < node_start || target_offset > node_end {
        return;
    }
    out.push(SyntaxNodeSpan {
        kind: node.kind,
        byte_range: node_start..node_end,
        label: node.label.as_ref().map(|s| s.to_string()),
        has_error: node.has_error,
        depth,
    });

    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        let c_end = cursor + len;
        if let GreenElement::Node(child_node) = child {
            let contains = if c_end == node_end {
                target_offset >= cursor && target_offset <= c_end
            } else {
                target_offset >= cursor && target_offset < c_end
            };
            if contains {
                collect_enclosing(child_node, cursor, target_offset, depth + 1, out);
                break;
            }
        }
        cursor = c_end;
    }
}

/// Expands `current` byte selection to the next strictly larger enclosing CST token or node
/// (`identifier -> arg list -> block -> fn/method -> impl/class -> source file`).
pub fn expand_selection_range(tree: &SyntaxTree, current: Range<usize>) -> Range<usize> {
    let len = tree.byte_len();
    if len == 0 {
        return 0..0;
    }
    let start = current.start.min(len);
    let end = current.end.min(len).max(start);

    // First check leaf token containing `start` when selection is empty or inside a single identifier.
    if let Some(tok_range) = leaf_token_at_offset(tree.root(), 0, start)
        && tok_range.start <= start
        && tok_range.end >= end
        && (tok_range.start < start || tok_range.end > end)
    {
        return tok_range;
    }

    for span in enclosing_nodes_at_offset(tree, start) {
        if span.byte_range.start <= start
            && span.byte_range.end >= end
            && (span.byte_range.start < start || span.byte_range.end > end)
        {
            return span.byte_range;
        }
    }
    0..len
}

/// Shrinks `current` byte selection to the largest proper child CST node containing `cursor_offset`.
pub fn shrink_selection_range(
    tree: &SyntaxTree,
    current: Range<usize>,
    cursor_offset: usize,
) -> Range<usize> {
    let chain = enclosing_nodes_at_offset(tree, cursor_offset);
    // `chain` is innermost -> outermost; find the largest span strictly inside `current`.
    for span in chain.iter().rev() {
        let r = &span.byte_range;
        if r.start >= current.start
            && r.end <= current.end
            && (r.start > current.start || r.end < current.end)
        {
            return r.clone();
        }
    }
    if let Some(tok_r) = leaf_token_at_offset(tree.root(), 0, cursor_offset)
        && tok_r.start >= current.start
        && tok_r.end <= current.end
    {
        return tok_r;
    }
    current
}

fn leaf_token_at_offset(node: &GreenNode, node_start: usize, offset: usize) -> Option<Range<usize>> {
    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        let c_end = cursor + len;
        if offset >= cursor && offset < c_end {
            return match child {
                GreenElement::Token(t) if t.kind != CstKind::Trivia => Some(cursor..c_end),
                GreenElement::Token(_) => None,
                GreenElement::Node(n) => leaf_token_at_offset(n, cursor, offset),
            };
        }
        cursor = c_end;
    }
    None
}

/// Collects absolute byte ranges of all `CstKind::ErrorNode` recovery subtrees inside `tree`.
pub fn cst_error_ranges(tree: &SyntaxTree) -> Vec<Range<usize>> {
    let mut errs = Vec::new();
    if tree.has_errors() {
        walk_errors(tree.root(), 0, &mut errs);
    }
    errs
}

fn walk_errors(node: &GreenNode, node_start: usize, out: &mut Vec<Range<usize>>) {
    if node.kind == CstKind::ErrorNode {
        out.push(node_start..node_start + node.byte_len);
        return;
    }
    if !node.has_error {
        return;
    }
    let mut cursor = node_start;
    for child in &node.children {
        let len = child.byte_len();
        if let GreenElement::Node(n) = child {
            walk_errors(n, cursor, out);
        } else if child.kind() == CstKind::ErrorNode {
            out.push(cursor..cursor + len);
        }
        cursor += len;
    }
}
