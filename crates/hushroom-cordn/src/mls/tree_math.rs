//! Left-balanced binary tree arithmetic for MLS ratchet trees (RFC 9420 §7.1 / Appendix C).

pub fn node_count(leaf_count: usize) -> usize {
    assert!(leaf_count > 0, "leaf_count must be positive");
    2 * leaf_count - 1
}

pub fn leaf_to_node(leaf_index: usize) -> usize {
    2 * leaf_index
}

pub fn node_to_leaf(node_index: usize) -> usize {
    assert!(is_leaf(node_index), "node {node_index} is not a leaf");
    node_index / 2
}

pub fn is_leaf(node_index: usize) -> bool {
    node_index.is_multiple_of(2)
}

pub fn is_parent(node_index: usize) -> bool {
    !node_index.is_multiple_of(2)
}

pub fn level(node_index: usize) -> u32 {
    if is_leaf(node_index) {
        return 0;
    }
    let mut x = node_index;
    let mut k = 0;
    while x % 2 == 1 {
        x >>= 1;
        k += 1;
    }
    k
}

pub fn left(node_index: usize) -> usize {
    let k = level(node_index);
    assert!(k > 0, "leaves have no children");
    node_index ^ (1usize << (k - 1))
}

pub fn right(node_index: usize) -> usize {
    let k = level(node_index);
    assert!(k > 0, "leaves have no children");
    node_index ^ (3usize << (k - 1))
}

pub fn root(leaf_count: usize) -> usize {
    if leaf_count <= 1 {
        return 0;
    }
    let mut pow = 1usize;
    while pow < leaf_count {
        pow <<= 1;
    }
    pow - 1
}

fn parent_step(node_index: usize, total_nodes: usize) -> usize {
    let mut cur = node_index;
    loop {
        let k = level(cur);
        let b = (cur >> (k + 1)) & 1;
        let p = if b == 0 {
            cur + (1usize << k)
        } else {
            cur - (1usize << k)
        };
        if p < total_nodes {
            return p;
        }
        cur = p;
    }
}

pub fn parent(node_index: usize, total_nodes: usize) -> Option<usize> {
    if total_nodes == 0 || node_index >= total_nodes {
        return None;
    }
    let leaf_count = total_nodes.div_ceil(2);
    if node_index == root(leaf_count) {
        return None;
    }
    Some(parent_step(node_index, total_nodes))
}

pub fn sibling(node_index: usize, total_nodes: usize) -> Option<usize> {
    let p = parent(node_index, total_nodes)?;
    let l = left(p);
    let r = right(p);
    Some(if node_index == l { r } else { l })
}

pub fn direct_path(leaf_index: usize, leaf_count: usize) -> Vec<usize> {
    assert!(leaf_count > 0 && leaf_index < leaf_count);
    let n = node_count(leaf_count);
    let root_idx = root(leaf_count);
    let mut path = Vec::new();
    let mut current = leaf_to_node(leaf_index);
    while current != root_idx {
        current = parent_step(current, n);
        path.push(current);
    }
    path
}

pub fn copath(leaf_index: usize, leaf_count: usize) -> Vec<usize> {
    assert!(leaf_count > 0 && leaf_index < leaf_count);
    let n = node_count(leaf_count);
    let root_idx = root(leaf_count);
    let mut out = Vec::new();
    let mut current = leaf_to_node(leaf_index);
    while current != root_idx {
        out.push(sibling(current, n).unwrap());
        current = parent_step(current, n);
    }
    out
}

pub fn subtree_leaves(node_index: usize, leaf_count: usize) -> Vec<usize> {
    let mut out = Vec::new();
    collect_leaves(node_index, leaf_count, &mut out);
    out
}

fn collect_leaves(node_index: usize, leaf_count: usize, out: &mut Vec<usize>) {
    if is_leaf(node_index) {
        let leaf = node_to_leaf(node_index);
        if leaf < leaf_count {
            out.push(leaf);
        }
        return;
    }
    collect_leaves(left(node_index), leaf_count, out);
    collect_leaves(right(node_index), leaf_count, out);
}

pub fn padded_leaf_width(leaf_count: usize) -> usize {
    leaf_count.max(1).next_power_of_two()
}
