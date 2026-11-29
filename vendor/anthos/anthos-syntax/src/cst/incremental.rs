//! Incremental `EditDelta` CST reparsing with `O(1)` `Arc<GreenNode>` subtree reuse.

use super::parser::parse_slice_elements;
use super::{CstKind, EditDelta, GreenNode, SyntaxTree};

/// Reparses only the dirty top-level region touched by `delta`, reusing untouched prefix and
/// suffix `GreenElement`s (`Arc<GreenNode>`) in `O(1)`.
pub(super) fn reparse_tree_incremental(
    prev: &SyntaxTree,
    new_source: &str,
    delta: EditDelta,
) -> SyntaxTree {
    let lang = prev.lang();
    let old_len = prev.byte_len();
    let expected_new_len = (old_len as isize)
        + (delta.new_end_byte as isize)
        - (delta.old_end_byte as isize);

    // Guard against inconsistent deltas or tiny files where full parse is already sub-microsecond.
    if delta.old_end_byte < delta.start_byte
        || delta.new_end_byte < delta.start_byte
        || delta.old_end_byte > old_len
        || delta.new_end_byte > new_source.len()
        || expected_new_len != new_source.len() as isize
        || prev.root().children.len() < 4
    {
        return SyntaxTree::parse(new_source, lang);
    }

    let children = &prev.root().children;
    let mut elem_ranges = Vec::with_capacity(children.len());
    let mut cursor = 0usize;
    for ch in children {
        let len = ch.byte_len();
        elem_ranges.push(cursor..cursor + len);
        cursor += len;
    }

    // 1. Find safe prefix count: strictly preceding `delta.start_byte` (leaving 1 buffer element
    //    if `delta.start_byte` touches an item boundary so adjacent attributes/doc-comments attach cleanly).
    let mut prefix_count = 0usize;
    for (idx, r) in elem_ranges.iter().enumerate() {
        if r.end < delta.start_byte {
            prefix_count = idx + 1;
        } else {
            break;
        }
    }
    // Step back across trailing trivia so the dirty slice starts cleanly on a line/item boundary.
    while prefix_count > 0 && children[prefix_count - 1].kind() == CstKind::Trivia {
        prefix_count -= 1;
    }
    let dirty_old_start = elem_ranges
        .get(prefix_count)
        .map_or(0, |r| r.start);

    // 2. Find safe suffix start index: strictly after `delta.old_end_byte`.
    let mut suffix_idx = children.len();
    for (idx, r) in elem_ranges.iter().enumerate().rev() {
        if r.start > delta.old_end_byte && idx > prefix_count {
            suffix_idx = idx;
        } else {
            break;
        }
    }
    while suffix_idx < children.len() && children[suffix_idx].kind() == CstKind::Trivia {
        suffix_idx += 1;
    }

    let dirty_old_end = if suffix_idx < children.len() {
        elem_ranges[suffix_idx].start
    } else {
        old_len
    };
    let shift = (delta.new_end_byte as isize) - (delta.old_end_byte as isize);
    let dirty_new_end_isize = (dirty_old_end as isize) + shift;
    if dirty_new_end_isize < dirty_old_start as isize
        || (dirty_new_end_isize as usize) > new_source.len()
    {
        return SyntaxTree::parse(new_source, lang);
    }
    let dirty_new_end = dirty_new_end_isize as usize;

    if !new_source.is_char_boundary(dirty_old_start) || !new_source.is_char_boundary(dirty_new_end) {
        return SyntaxTree::parse(new_source, lang);
    }

    let dirty_slice = &new_source[dirty_old_start..dirty_new_end];
    let reparsed_middle = parse_slice_elements(dirty_slice, lang);

    // If the edited slice introduced an unclosed delimiter (`ErrorNode` at top level) that could
    // spill into suffix items, do a full lossless parse so error recovery spans accurately.
    if reparsed_middle.iter().any(|e| e.kind() == CstKind::ErrorNode) {
        return SyntaxTree::parse(new_source, lang);
    }

    let mut merged =
        Vec::with_capacity(prefix_count + reparsed_middle.len() + (children.len() - suffix_idx));
    merged.extend_from_slice(&children[..prefix_count]);
    merged.extend(reparsed_middle);
    merged.extend_from_slice(&children[suffix_idx..]);

    let new_root = GreenNode::new(CstKind::SourceFile, None, merged);
    debug_assert_eq!(new_root.byte_len, new_source.len());
    SyntaxTree {
        lang,
        root: new_root,
    }
}
