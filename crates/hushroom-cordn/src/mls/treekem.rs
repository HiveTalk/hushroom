//! TreeKEM, RFC 9420 section 7: the secrets along a committer's path, what a
//! receiver takes from an UpdatePath, and the parent hashes that tie a path to
//! the tree it was made for.
//!
//! A path secret exists for each node of the *filtered* direct path only
//! (section 7.4). A node whose copath child has nobody under it is skipped,
//! and the next secret is derived from the last one that was used, not from
//! one that would have belonged to the skipped node.

use super::crypto::{self, MlsCryptoError};
use super::group::GroupError;
use super::messages::UpdatePath;
use super::tree::{LeafNode, RatchetTree, TreeNode, UpdatePathNode};
use super::tree_math;
use std::collections::{BTreeMap, HashSet};

/// One node of a filtered direct path with the secret and key pair it holds.
#[derive(Clone, Debug)]
pub struct PathStep {
    pub node: usize,
    pub path_secret: Vec<u8>,
    pub private_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(PathStep {
    path_secret,
    private_key
});

/// The secrets a path gives: one step per node, and the commit secret that
/// follows the last of them.
#[derive(Clone, Debug)]
pub struct PathSecrets {
    pub steps: Vec<PathStep>,
    pub commit_secret: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(PathSecrets { commit_secret });

/// A committer's new path as it goes on the wire, with the secrets behind it.
#[derive(Clone, Debug)]
pub struct SealedPath {
    pub update_path: UpdatePath,
    pub secrets: PathSecrets,
}

fn walk(nodes: &[usize], first: &[u8]) -> Result<PathSecrets, MlsCryptoError> {
    let mut steps = Vec::with_capacity(nodes.len());
    let mut secret = first.to_vec();
    for &node in nodes {
        let node_secret = zeroize::Zeroizing::new(crypto::derive_secret(&secret, "node")?);
        let mut pair = crypto::hpke_derive_key_pair(&node_secret)?;
        let next = crypto::derive_secret(&secret, "path")?;
        steps.push(PathStep {
            node,
            path_secret: secret,
            private_key: std::mem::take(&mut pair.private_key),
            public_key: std::mem::take(&mut pair.public_key),
        });
        secret = next;
    }
    Ok(PathSecrets {
        steps,
        commit_secret: secret,
    })
}

/// The secrets for a committer at `leaf`, starting from `first` at the lowest
/// node of its filtered direct path. With nobody else in the tree there is no
/// such node and `first` is the commit secret.
pub fn committer_secrets(
    tree: &RatchetTree,
    leaf: usize,
    first: &[u8],
) -> Result<PathSecrets, MlsCryptoError> {
    let (path, _) = tree.filtered_direct_path(leaf);
    walk(&path, first)
}

/// The tree hash of each copath node of `leaf`, by level of the direct path,
/// taken before the path is replaced.
pub fn sibling_hashes(tree: &RatchetTree, leaf: usize) -> BTreeMap<usize, [u8; 32]> {
    let path = tree_math::direct_path(leaf, tree.leaf_count);
    let total = tree_math::node_count(tree.leaf_count);
    let mut hashes = BTreeMap::new();
    for level in 0..path.len() {
        let child = if level == 0 {
            tree_math::leaf_to_node(leaf)
        } else {
            path[level - 1]
        };
        if let Some(sibling) = tree_math::sibling(child, total) {
            hashes.insert(level, tree.tree_hash_node(sibling));
        }
    }
    hashes
}

fn parent_hash_input(encryption_key: &[u8], parent_hash: &[u8], sibling_hash: &[u8]) -> Vec<u8> {
    let mut w = super::tls::TlsWriter::default();
    w.put_opaque_varint(encryption_key);
    w.put_opaque_varint(parent_hash);
    w.put_opaque_varint(sibling_hash);
    w.into_bytes()
}

/// The parent hash of each node of a path, by the node's index, and the one
/// the path's leaf carries.
pub type PathParentHashes = (BTreeMap<usize, Vec<u8>>, Vec<u8>);

/// The parent hash of each node on the filtered direct path of `leaf`, and the
/// one its leaf carries, for a path whose public keys are already in the tree.
pub fn path_parent_hashes(
    tree: &RatchetTree,
    leaf: usize,
    siblings: &BTreeMap<usize, [u8; 32]>,
) -> Result<PathParentHashes, GroupError> {
    let (filtered, _) = tree.filtered_direct_path(leaf);
    let Some(&top) = filtered.last() else {
        return Ok((BTreeMap::new(), Vec::new()));
    };
    let full = tree_math::direct_path(leaf, tree.leaf_count);
    let level_of = |node: usize| {
        full.iter()
            .position(|&n| n == node)
            .ok_or_else(|| GroupError::Invalid("path node is not on the direct path".into()))
    };
    let hash_below = |parent: usize, parent_hash: &[u8]| -> Result<Vec<u8>, GroupError> {
        let Some(TreeNode::Parent(node)) = tree.get_node(parent) else {
            return Ok(Vec::new());
        };
        let sibling = siblings
            .get(&level_of(parent)?)
            .ok_or_else(|| GroupError::Invalid("missing sibling hash for the path".into()))?;
        Ok(crypto::sha256(&parent_hash_input(
            &node.encryption_key,
            parent_hash,
            sibling,
        ))
        .to_vec())
    };

    let mut hashes: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    hashes.insert(top, Vec::new());
    for pair in filtered.windows(2).rev() {
        let (below, parent) = (pair[0], pair[1]);
        let above = hashes.get(&parent).cloned().unwrap_or_default();
        hashes.insert(below, hash_below(parent, &above)?);
    }
    let lowest = filtered[0];
    let above = hashes.get(&lowest).cloned().unwrap_or_default();
    let leaf_hash = hash_below(lowest, &above)?;
    Ok((hashes, leaf_hash))
}

/// Checks every parent node against RFC 9420 section 7.9.2: each one is
/// vouched for by the parent hash of exactly one side below it. Says which
/// node fails.
pub fn parent_hash_fault(tree: &RatchetTree) -> Option<String> {
    if tree.leaf_count == 0 {
        return None;
    }
    for index in tree.parent_node_indices() {
        let Some(TreeNode::Parent(node)) = tree.get_node(index) else {
            continue;
        };
        let unmerged: HashSet<u32> = node.unmerged_leaves.iter().copied().collect();
        let left = tree_math::left(index);
        let right = tree_math::right(index);
        let vouched_from = |side: usize, other: usize| {
            let expected = crypto::sha256(&parent_hash_input(
                &node.encryption_key,
                &node.parent_hash,
                &tree.original_tree_hash_node(other, &unmerged),
            ));
            tree.resolution_excluding(side, &unmerged)
                .into_iter()
                .any(|n| tree.parent_hash_of(n) == Some(expected.as_slice()))
        };
        let from_left = vouched_from(left, right);
        let from_right = vouched_from(right, left);
        if from_left == from_right {
            return Some(format!(
                "parent node {index} invalid (matched left={from_left} right={from_right})"
            ));
        }
    }
    None
}

fn set_path_parent_hashes(tree: &mut RatchetTree, leaf: usize, hashes: &BTreeMap<usize, Vec<u8>>) {
    let (filtered, _) = tree.filtered_direct_path(leaf);
    for node in filtered {
        if let Some(TreeNode::Parent(mut parent)) = tree.get_node(node).cloned() {
            parent.parent_hash = hashes.get(&node).cloned().unwrap_or_default();
            tree.set_parent(node, Some(parent));
        }
    }
}

/// Puts a committer's UpdatePath into the tree: its leaf, the public key of
/// each node on its filtered direct path, and the parent hashes between them.
/// Refuses a path whose leaf does not carry the parent hash the path gives.
pub fn merge_update_path(
    tree: &mut RatchetTree,
    sender_leaf: usize,
    path: &UpdatePath,
) -> Result<(), GroupError> {
    if sender_leaf >= tree.leaf_count {
        return Err(GroupError::Invalid(
            "UpdatePath sender is not in the tree".into(),
        ));
    }
    let siblings = sibling_hashes(tree, sender_leaf);
    tree.set_leaf(sender_leaf, Some(path.leaf_node.clone()));
    tree.apply_update_path(sender_leaf, &path.nodes)
        .map_err(GroupError::Invalid)?;
    let (hashes, leaf_hash) = path_parent_hashes(tree, sender_leaf, &siblings)?;
    if !path.nodes.is_empty()
        && path.leaf_node.parent_hash.as_deref().unwrap_or(&[]) != leaf_hash.as_slice()
    {
        return Err(GroupError::Invalid(
            "Parent hash verification failed for UpdatePath".into(),
        ));
    }
    set_path_parent_hashes(tree, sender_leaf, &hashes);
    Ok(())
}

fn resolution_without(tree: &RatchetTree, node: usize, new_leaves: &HashSet<usize>) -> Vec<usize> {
    tree.resolution(node)
        .into_iter()
        .filter(|&n| !(tree_math::is_leaf(n) && new_leaves.contains(&tree_math::node_to_leaf(n))))
        .collect()
}

/// The lowest node on the filtered direct path of `sender_leaf` that is also
/// above `other_leaf`, as an index into that filtered path.
fn common_step(
    tree: &RatchetTree,
    sender_leaf: usize,
    other_leaf: usize,
) -> Option<(usize, Vec<usize>, Vec<usize>)> {
    if sender_leaf >= tree.leaf_count || other_leaf >= tree.leaf_count {
        return None;
    }
    let other_path = tree_math::direct_path(other_leaf, tree.leaf_count);
    let common = tree_math::direct_path(sender_leaf, tree.leaf_count)
        .into_iter()
        .find(|n| other_path.contains(n))?;
    let (filtered, copath) = tree.filtered_direct_path(sender_leaf);
    let at = filtered.iter().position(|&n| n == common)?;
    Some((at, filtered, copath))
}

/// What the member at `my_leaf` takes from an UpdatePath already merged into
/// `tree`: the path secret sealed to one of its keys, and from it the key of
/// every node from the common ancestor to the root, and the commit secret.
/// Each derived key must be the one the path published (section 12.4.2).
#[allow(clippy::too_many_arguments)]
pub fn open_update_path(
    tree: &RatchetTree,
    sender_leaf: usize,
    my_leaf: usize,
    nodes: &[UpdatePathNode],
    context: &[u8],
    new_leaves: &HashSet<usize>,
    leaf_private_key: &[u8],
    path_private_keys: &BTreeMap<usize, Vec<u8>>,
) -> Result<PathSecrets, GroupError> {
    let (at, filtered, copath) = common_step(tree, sender_leaf, my_leaf).ok_or_else(|| {
        GroupError::Invalid("no common ancestor with the UpdatePath sender".into())
    })?;
    if nodes.len() != filtered.len() {
        return Err(GroupError::Invalid(
            "UpdatePath does not match the sender's filtered direct path".into(),
        ));
    }
    let sealed = &nodes[at].encrypted_path_secret;
    let resolution = resolution_without(tree, copath[at], new_leaves);
    if sealed.len() != resolution.len() {
        return Err(GroupError::Invalid(format!(
            "UpdatePath node holds {} path secrets for a resolution of {}",
            sealed.len(),
            resolution.len()
        )));
    }

    let my_node = tree_math::leaf_to_node(my_leaf);
    let mut recovered = None;
    for (ciphertext, &holder) in sealed.iter().zip(&resolution) {
        let key = if holder == my_node {
            Some(leaf_private_key)
        } else {
            path_private_keys.get(&holder).map(Vec::as_slice)
        };
        let Some(key) = key else { continue };
        if let Ok(secret) = crypto::decrypt_with_label(
            key,
            "UpdatePathNode",
            context,
            &ciphertext.kem_output,
            &ciphertext.ciphertext,
        ) {
            recovered = Some(secret);
            break;
        }
    }
    let recovered = zeroize::Zeroizing::new(recovered.ok_or_else(|| {
        GroupError::Undecryptable("could not decrypt any UpdatePathNode path_secret".into())
    })?);

    let secrets = walk(&filtered[at..], &recovered)?;
    for (step, published) in secrets.steps.iter().zip(&nodes[at..]) {
        if step.public_key != published.encryption_key {
            return Err(GroupError::Invalid(format!(
                "UpdatePath key for node {} is not the one its path secret gives",
                step.node
            )));
        }
    }
    Ok(secrets)
}

/// The keys a new member takes from the path secret in its Welcome: every
/// node from its common ancestor with the signer up to the root. Each must be
/// the key the tree already shows for that node (section 12.4.3.1).
pub fn joiner_secrets(
    tree: &RatchetTree,
    signer_leaf: usize,
    my_leaf: usize,
    path_secret: &[u8],
) -> Result<Vec<PathStep>, GroupError> {
    let (at, filtered, _) = common_step(tree, signer_leaf, my_leaf).ok_or_else(|| {
        GroupError::Invalid("Welcome path secret has no node in the signer's path".into())
    })?;
    let mut secrets = walk(&filtered[at..], path_secret)?;
    for step in &secrets.steps {
        let shown = match tree.get_node(step.node) {
            Some(TreeNode::Parent(parent)) => parent.encryption_key.as_slice(),
            _ => &[],
        };
        if step.public_key != shown {
            return Err(GroupError::Invalid(format!(
                "Welcome path secret does not give the key of node {}",
                step.node
            )));
        }
    }
    Ok(std::mem::take(&mut secrets.steps))
}

/// Seals each path secret to the resolution of the copath node beside it,
/// leaving out the members this same commit adds.
fn seal_secrets(
    tree: &RatchetTree,
    leaf: usize,
    steps: &[PathStep],
    context: &[u8],
    new_leaves: &HashSet<usize>,
) -> Result<Vec<UpdatePathNode>, GroupError> {
    let (_, copath) = tree.filtered_direct_path(leaf);
    let mut nodes = Vec::with_capacity(steps.len());
    for (step, &beside) in steps.iter().zip(&copath) {
        let mut sealed = Vec::new();
        for holder in resolution_without(tree, beside, new_leaves) {
            let key = match tree.get_node(holder) {
                Some(TreeNode::Leaf(leaf)) => &leaf.encryption_key,
                Some(TreeNode::Parent(parent)) => &parent.encryption_key,
                None => {
                    return Err(GroupError::Invalid(
                        "a blank node is in a copath resolution".into(),
                    ));
                }
            };
            sealed.push(crypto::encrypt_with_label(
                key,
                "UpdatePathNode",
                context,
                &step.path_secret,
            )?);
        }
        nodes.push(UpdatePathNode {
            encryption_key: step.public_key.clone(),
            encrypted_path_secret: sealed,
        });
    }
    Ok(nodes)
}

/// Makes a committer's new path and puts it into the tree.
///
/// `leaf_for` is handed the parent hash the new leaf must carry and returns
/// that leaf, signed. `context_for` is handed the tree with the whole path in
/// it and returns the group context the path secrets are sealed under.
pub fn seal_update_path(
    tree: &mut RatchetTree,
    leaf: usize,
    first_secret: &[u8],
    new_leaves: &HashSet<usize>,
    leaf_for: impl FnOnce(Vec<u8>) -> Result<LeafNode, GroupError>,
    context_for: impl FnOnce(&RatchetTree) -> Vec<u8>,
) -> Result<SealedPath, GroupError> {
    if leaf >= tree.leaf_count {
        return Err(GroupError::Invalid("committer is not in the tree".into()));
    }
    let secrets = committer_secrets(tree, leaf, first_secret)?;
    let siblings = sibling_hashes(tree, leaf);
    let public: Vec<UpdatePathNode> = secrets
        .steps
        .iter()
        .map(|step| UpdatePathNode {
            encryption_key: step.public_key.clone(),
            encrypted_path_secret: Vec::new(),
        })
        .collect();
    tree.apply_update_path(leaf, &public)
        .map_err(GroupError::Invalid)?;
    let (hashes, leaf_hash) = path_parent_hashes(tree, leaf, &siblings)?;
    set_path_parent_hashes(tree, leaf, &hashes);

    let leaf_node = leaf_for(leaf_hash)?;
    tree.set_leaf(leaf, Some(leaf_node.clone()));
    let context = context_for(tree);
    let nodes = seal_secrets(tree, leaf, &secrets.steps, &context, new_leaves)?;
    Ok(SealedPath {
        update_path: UpdatePath { leaf_node, nodes },
        secrets,
    })
}
