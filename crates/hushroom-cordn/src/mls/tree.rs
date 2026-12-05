//! MLS Ratchet Tree nodes, LeafNode, ParentNode, tree hash, parent-hash validation,
//! filtered direct paths, resolution, and UpdatePath nodes.

use crate::mls::crypto::{self, HpkeCiphertext, MlsCryptoError};
use crate::mls::extensions::{Extension, RequiredCapabilities};
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use crate::mls::tree_math;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    Basic(Vec<u8>),
    X509(Vec<Vec<u8>>),
}

impl Credential {
    pub const TYPE_BASIC: u16 = 1;
    pub const TYPE_X509: u16 = 2;

    pub fn identity_hex(&self) -> Option<String> {
        match self {
            Self::Basic(b) => std::str::from_utf8(b)
                .ok()
                .map(str::trim)
                .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase),
            Self::X509(_) => None,
        }
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        match r.read_u16()? {
            Self::TYPE_BASIC => Ok(Self::Basic(r.read_opaque_varint()?)),
            Self::TYPE_X509 => Ok(Self::X509(
                r.read_vector_varint(|sub| sub.read_opaque_varint())?,
            )),
            t => Err(TlsError::InvalidValue(format!("unknown credential type {t}"))),
        }
    }
}

impl TlsEncode for Credential {
    fn encode_tls(&self, w: &mut TlsWriter) {
        match self {
            Self::Basic(id) => {
                w.put_u16(Self::TYPE_BASIC);
                w.put_opaque_varint(id);
            }
            Self::X509(certs) => {
                w.put_u16(Self::TYPE_X509);
                w.put_vector_varint_fn(|inner| {
                    for c in certs {
                        inner.put_opaque_varint(c);
                    }
                });
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub versions: Vec<u16>,
    pub ciphersuites: Vec<u16>,
    pub extensions: Vec<u16>,
    pub proposals: Vec<u16>,
    pub credentials: Vec<u16>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self::cordn_default()
    }
}

impl Capabilities {
    pub fn cordn_default() -> Self {
        Self {
            versions: vec![1],
            ciphersuites: vec![1],
            extensions: vec![
                crate::mls::extensions::GROUP_METADATA_EXTENSION_TYPE,
                crate::mls::extensions::APP_DATA_DICTIONARY_EXTENSION_TYPE,
            ],
            proposals: Vec::new(),
            credentials: vec![Credential::TYPE_BASIC],
        }
    }

    pub fn meets_requirements(&self, req: &RequiredCapabilities) -> Result<(), String> {
        for &e in &req.extension_types {
            if !self.extensions.contains(&e) {
                return Err(format!("missing required extension capability 0x{e:04x}"));
            }
        }
        for &p in &req.proposal_types {
            if !self.proposals.contains(&p) {
                return Err(format!("missing required proposal capability 0x{p:04x}"));
            }
        }
        for &c in &req.credential_types {
            if !self.credentials.contains(&c) {
                return Err(format!("missing required credential capability 0x{c:04x}"));
            }
        }
        Ok(())
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let read_list = |rd: &mut TlsReader<'_>| -> Result<Vec<u16>, TlsError> {
            let raw = rd.read_opaque_varint()?;
            let mut sub = TlsReader::new(&raw);
            let mut out = Vec::new();
            while sub.has_remaining() {
                out.push(sub.read_u16()?);
            }
            Ok(out)
        };
        Ok(Self {
            versions: read_list(r)?,
            ciphersuites: read_list(r)?,
            extensions: read_list(r)?,
            proposals: read_list(r)?,
            credentials: read_list(r)?,
        })
    }
}

impl TlsEncode for Capabilities {
    fn encode_tls(&self, w: &mut TlsWriter) {
        let put_list = |out: &mut TlsWriter, vals: &[u16]| {
            out.put_vector_varint_fn(|inner| {
                for &v in vals {
                    inner.put_u16(v);
                }
            });
        };
        put_list(w, &self.versions);
        put_list(w, &self.ciphersuites);
        put_list(w, &self.extensions);
        put_list(w, &self.proposals);
        put_list(w, &self.credentials);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifetime {
    pub not_before: u64,
    pub not_after: u64,
}

impl TlsEncode for Lifetime {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u64(self.not_before);
        w.put_u64(self.not_after);
    }
}

impl Lifetime {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            not_before: r.read_u64()?,
            not_after: r.read_u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafNodeSource {
    KeyPackage = 1,
    Update = 2,
    Commit = 3,
}

impl LeafNodeSource {
    pub fn from_u8(v: u8) -> Result<Self, TlsError> {
        match v {
            1 => Ok(Self::KeyPackage),
            2 => Ok(Self::Update),
            3 => Ok(Self::Commit),
            _ => Err(TlsError::InvalidValue(format!("unknown LeafNodeSource {v}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafNode {
    pub encryption_key: Vec<u8>,
    pub signature_key: Vec<u8>,
    pub credential: Credential,
    pub capabilities: Capabilities,
    pub leaf_node_source: LeafNodeSource,
    pub lifetime: Option<Lifetime>,
    pub parent_hash: Option<Vec<u8>>,
    pub extensions: Vec<Extension>,
    pub signature: Vec<u8>,
}

impl TlsEncode for LeafNode {
    fn encode_tls(&self, w: &mut TlsWriter) {
        self.encode_tbs_inner(w);
        w.put_opaque_varint(&self.signature);
    }
}

impl LeafNode {
    fn encode_tbs_inner(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.encryption_key);
        w.put_opaque_varint(&self.signature_key);
        self.credential.encode_tls(w);
        self.capabilities.encode_tls(w);
        w.put_u8(self.leaf_node_source as u8);
        match self.leaf_node_source {
            LeafNodeSource::KeyPackage => {
                self.lifetime
                    .unwrap_or(Lifetime {
                        not_before: 0,
                        not_after: 0,
                    })
                    .encode_tls(w);
            }
            LeafNodeSource::Update => {}
            LeafNodeSource::Commit => {
                w.put_opaque_varint(self.parent_hash.as_deref().unwrap_or(&[]));
            }
        }
        w.put_vector_varint(&self.extensions);
    }

    pub fn encode_tbs(&self, group_id: Option<&[u8]>, leaf_index: Option<u32>) -> Vec<u8> {
        let mut w = TlsWriter::default();
        self.encode_tbs_inner(&mut w);
        if self.leaf_node_source != LeafNodeSource::KeyPackage {
            if let (Some(gid), Some(li)) = (group_id, leaf_index) {
                w.put_opaque_varint(gid);
                w.put_u32(li);
            }
        }
        w.into_bytes()
    }

    pub fn verify_signature(&self, group_id: Option<&[u8]>, leaf_index: Option<u32>) -> bool {
        let tbs = self.encode_tbs(group_id, leaf_index);
        crypto::verify_with_label(&self.signature_key, "LeafNodeTBS", &tbs, &self.signature)
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let encryption_key = r.read_opaque_varint()?;
        let signature_key = r.read_opaque_varint()?;
        let credential = Credential::decode_tls(r)?;
        let capabilities = Capabilities::decode_tls(r)?;
        let leaf_node_source = LeafNodeSource::from_u8(r.read_u8()?)?;
        let mut lifetime = None;
        let mut parent_hash = None;
        match leaf_node_source {
            LeafNodeSource::KeyPackage => lifetime = Some(Lifetime::decode_tls(r)?),
            LeafNodeSource::Update => {}
            LeafNodeSource::Commit => parent_hash = Some(r.read_opaque_varint()?),
        }
        let extensions = r.read_vector_varint(Extension::decode_tls)?;
        let signature = r.read_opaque_varint()?;
        Ok(Self {
            encryption_key,
            signature_key,
            credential,
            capabilities,
            leaf_node_source,
            lifetime,
            parent_hash,
            extensions,
            signature,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentNode {
    pub encryption_key: Vec<u8>,
    pub parent_hash: Vec<u8>,
    pub unmerged_leaves: Vec<u32>,
}

impl TlsEncode for ParentNode {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.encryption_key);
        w.put_opaque_varint(&self.parent_hash);
        w.put_vector_varint_fn(|inner| {
            for &l in &self.unmerged_leaves {
                inner.put_u32(l);
            }
        });
    }
}

impl ParentNode {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let encryption_key = r.read_opaque_varint()?;
        let parent_hash = r.read_opaque_varint()?;
        let ul_bytes = r.read_opaque_varint()?;
        let mut ul_r = TlsReader::new(&ul_bytes);
        let mut unmerged_leaves = Vec::new();
        while ul_r.has_remaining() {
            unmerged_leaves.push(ul_r.read_u32()?);
        }
        Ok(Self {
            encryption_key,
            parent_hash,
            unmerged_leaves,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeNode {
    Leaf(LeafNode),
    Parent(ParentNode),
}

impl TlsEncode for TreeNode {
    fn encode_tls(&self, w: &mut TlsWriter) {
        match self {
            Self::Leaf(l) => {
                w.put_u8(1);
                l.encode_tls(w);
            }
            Self::Parent(p) => {
                w.put_u8(2);
                p.encode_tls(w);
            }
        }
    }
}

impl TreeNode {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        match r.read_u8()? {
            1 => Ok(Self::Leaf(LeafNode::decode_tls(r)?)),
            2 => Ok(Self::Parent(ParentNode::decode_tls(r)?)),
            t => Err(TlsError::InvalidValue(format!("unknown tree node type {t}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePathNode {
    pub encryption_key: Vec<u8>,
    pub encrypted_path_secret: Vec<HpkeCiphertext>,
}

impl TlsEncode for UpdatePathNode {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.encryption_key);
        w.put_vector_varint(&self.encrypted_path_secret);
    }
}

impl UpdatePathNode {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            encryption_key: r.read_opaque_varint()?,
            encrypted_path_secret: r.read_vector_varint(HpkeCiphertext::decode_tls)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct PathSecretAndKey {
    pub path_secret: Vec<u8>,
    pub private_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct RatchetTree {
    nodes: Vec<Option<TreeNode>>,
    pub leaf_count: usize,
}

impl TlsEncode for RatchetTree {
    fn encode_tls(&self, w: &mut TlsWriter) {
        let total = if self.leaf_count > 0 {
            tree_math::node_count(self.leaf_count)
        } else {
            0
        };
        let mut last_present = None;
        for i in (0..total).rev() {
            if self.get_node(i).is_some() {
                last_present = Some(i);
                break;
            }
        }
        let serialize_count = last_present.map(|i| i + 1).unwrap_or(0);
        w.put_vector_varint_fn(|inner| {
            for i in 0..serialize_count {
                match self.get_node(i) {
                    Some(node) => {
                        inner.put_u8(1);
                        node.encode_tls(inner);
                    }
                    None => inner.put_u8(0),
                }
            }
        });
    }
}

impl RatchetTree {
    pub fn new(initial_leaf_count: usize) -> Self {
        let n = if initial_leaf_count > 0 {
            tree_math::node_count(initial_leaf_count)
        } else {
            0
        };
        Self {
            nodes: vec![None; n],
            leaf_count: initial_leaf_count,
        }
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let tree_bytes = r.read_opaque_varint()?;
        let mut tr = TlsReader::new(&tree_bytes);
        let mut nodes = Vec::new();
        while tr.has_remaining() {
            match tr.read_u8()? {
                0 => nodes.push(None),
                1 => nodes.push(Some(TreeNode::decode_tls(&mut tr)?)),
                other => {
                    return Err(TlsError::InvalidValue(format!(
                        "invalid RatchetTree optional node presence byte {other}"
                    )))
                }
            }
        }
        let mut max_leaf_plus_one = 0usize;
        for (i, n) in nodes.iter().enumerate() {
            if tree_math::is_leaf(i) && n.is_some() {
                max_leaf_plus_one = tree_math::node_to_leaf(i) + 1;
            }
        }
        let from_nodes = if nodes.is_empty() {
            0
        } else {
            (nodes.len() + 1) / 2
        };
        let leaf_count = from_nodes.max(max_leaf_plus_one);
        Ok(Self { nodes, leaf_count })
    }

    pub fn get_node(&self, node_idx: usize) -> Option<&TreeNode> {
        self.nodes.get(node_idx).and_then(|o| o.as_ref())
    }

    pub fn get_leaf(&self, leaf_idx: usize) -> Option<&LeafNode> {
        match self.get_node(tree_math::leaf_to_node(leaf_idx))? {
            TreeNode::Leaf(l) => Some(l),
            TreeNode::Parent(_) => None,
        }
    }

    pub fn set_leaf(&mut self, leaf_idx: usize, leaf: Option<LeafNode>) {
        if leaf_idx >= self.leaf_count {
            self.leaf_count = leaf_idx + 1;
        }
        let node_idx = tree_math::leaf_to_node(leaf_idx);
        if self.nodes.len() <= node_idx {
            self.nodes.resize(node_idx + 1, None);
        }
        self.nodes[node_idx] = leaf.map(TreeNode::Leaf);
    }

    pub fn set_parent(&mut self, node_idx: usize, parent: Option<ParentNode>) {
        assert!(tree_math::is_parent(node_idx));
        if self.nodes.len() <= node_idx {
            self.nodes.resize(node_idx + 1, None);
        }
        self.nodes[node_idx] = parent.map(TreeNode::Parent);
    }

    pub fn add_leaf(&mut self, leaf: LeafNode) -> Result<usize, String> {
        for i in 0..self.leaf_count {
            if let Some(ex) = self.get_leaf(i) {
                if ex.encryption_key == leaf.encryption_key {
                    return Err(format!("Duplicate encryption key at leaf {i}"));
                }
            }
        }
        let leaf_index = (0..self.leaf_count)
            .find(|&i| self.get_leaf(i).is_none())
            .unwrap_or_else(|| {
                let appended = self.leaf_count;
                self.leaf_count += 1;
                let new_nodes = tree_math::node_count(self.leaf_count);
                if self.nodes.len() < new_nodes {
                    self.nodes.resize(new_nodes, None);
                }
                appended
            });
        self.set_leaf(leaf_index, Some(leaf));
        for node_idx in tree_math::direct_path(leaf_index, self.leaf_count) {
            if let Some(TreeNode::Parent(p)) = self.nodes.get_mut(node_idx).and_then(|o| o.as_mut())
            {
                p.unmerged_leaves.push(leaf_index as u32);
            }
        }
        Ok(leaf_index)
    }

    pub fn update_leaf(&mut self, leaf_index: usize, leaf: LeafNode) {
        self.set_leaf(leaf_index, Some(leaf));
        for node_idx in tree_math::direct_path(leaf_index, self.leaf_count) {
            if node_idx < self.nodes.len() {
                self.nodes[node_idx] = None;
            }
        }
    }

    pub fn remove_leaf(&mut self, leaf_index: usize) {
        self.set_leaf(leaf_index, None);
        for node_idx in tree_math::direct_path(leaf_index, self.leaf_count) {
            if node_idx < self.nodes.len() {
                self.nodes[node_idx] = None;
            }
        }
        while self.leaf_count > 0 && self.get_leaf(self.leaf_count - 1).is_none() {
            self.leaf_count -= 1;
        }
        let eff_nodes = if self.leaf_count > 0 {
            tree_math::node_count(self.leaf_count)
        } else {
            0
        };
        if self.nodes.len() > eff_nodes {
            self.nodes.truncate(eff_nodes);
        }
    }

    pub fn tree_hash(&self) -> [u8; 32] {
        self.tree_hash_node(tree_math::root(self.leaf_count))
    }

    pub fn tree_hash_node(&self, node_idx: usize) -> [u8; 32] {
        self.original_tree_hash_node(node_idx, &HashSet::new())
    }

    pub fn original_tree_hash_node(&self, node_idx: usize, excluded_leaves: &HashSet<u32>) -> [u8; 32] {
        if tree_math::is_leaf(node_idx) {
            let leaf_idx = tree_math::node_to_leaf(node_idx) as u32;
            let mut w = TlsWriter::default();
            w.put_u8(1);
            w.put_u32(leaf_idx);
            let leaf = if excluded_leaves.contains(&leaf_idx) {
                None
            } else {
                self.get_leaf(leaf_idx as usize)
            };
            match leaf {
                Some(l) => {
                    w.put_u8(1);
                    l.encode_tls(&mut w);
                }
                None => w.put_u8(0),
            }
            return crypto::sha256(w.as_slice());
        }

        let left_hash = self.original_tree_hash_node(tree_math::left(node_idx), excluded_leaves);
        let right_hash = self.original_tree_hash_node(tree_math::right(node_idx), excluded_leaves);
        let mut w = TlsWriter::default();
        w.put_u8(2);
        match self.get_node(node_idx) {
            Some(TreeNode::Parent(p)) => {
                w.put_u8(1);
                let filtered = ParentNode {
                    encryption_key: p.encryption_key.clone(),
                    parent_hash: p.parent_hash.clone(),
                    unmerged_leaves: p
                        .unmerged_leaves
                        .iter()
                        .copied()
                        .filter(|l| !excluded_leaves.contains(l))
                        .collect(),
                };
                filtered.encode_tls(&mut w);
            }
            _ => w.put_u8(0),
        }
        w.put_opaque_varint(&left_hash);
        w.put_opaque_varint(&right_hash);
        crypto::sha256(w.as_slice())
    }

    pub fn resolution(&self, node_idx: usize) -> Vec<usize> {
        self.resolution_excluding(node_idx, &HashSet::new())
    }

    pub fn resolution_excluding(
        &self,
        node_idx: usize,
        excluded_leaves: &HashSet<u32>,
    ) -> Vec<usize> {
        if tree_math::is_leaf(node_idx) {
            let leaf_idx = tree_math::node_to_leaf(node_idx) as u32;
            if excluded_leaves.contains(&leaf_idx) || self.get_leaf(leaf_idx as usize).is_none() {
                return Vec::new();
            }
            return vec![node_idx];
        }
        if let Some(TreeNode::Parent(p)) = self.get_node(node_idx) {
            let mut out = vec![node_idx];
            for &ul in &p.unmerged_leaves {
                if !excluded_leaves.contains(&ul) {
                    out.push(tree_math::leaf_to_node(ul as usize));
                }
            }
            return out;
        }
        let mut out = self.resolution_excluding(tree_math::left(node_idx), excluded_leaves);
        out.extend(self.resolution_excluding(tree_math::right(node_idx), excluded_leaves));
        out
    }

    pub fn filtered_direct_path(&self, leaf_idx: usize) -> (Vec<usize>, Vec<usize>) {
        let dp = tree_math::direct_path(leaf_idx, self.leaf_count);
        let cp = tree_math::copath(leaf_idx, self.leaf_count);
        let mut f_dp = Vec::new();
        let mut f_cp = Vec::new();
        for (d, c) in dp.into_iter().zip(cp) {
            if !self.resolution(c).is_empty() {
                f_dp.push(d);
                f_cp.push(c);
            }
        }
        (f_dp, f_cp)
    }

    pub fn apply_update_path(
        &mut self,
        sender_leaf: usize,
        path_nodes: &[UpdatePathNode],
    ) -> Result<(), String> {
        let (f_dp, _) = self.filtered_direct_path(sender_leaf);
        if path_nodes.len() != f_dp.len() {
            return Err(format!(
                "UpdatePath node count {} != filtered direct path len {}",
                path_nodes.len(),
                f_dp.len()
            ));
        }
        for (node_idx, pn) in f_dp.into_iter().zip(path_nodes) {
            self.set_parent(
                node_idx,
                Some(ParentNode {
                    encryption_key: pn.encryption_key.clone(),
                    parent_hash: Vec::new(),
                    unmerged_leaves: Vec::new(),
                }),
            );
        }
        Ok(())
    }

    pub fn derive_path_secrets(
        &self,
        leaf_idx: usize,
        leaf_secret: &[u8],
    ) -> Result<Vec<PathSecretAndKey>, MlsCryptoError> {
        let dp = tree_math::direct_path(leaf_idx, self.leaf_count);
        let mut out = Vec::with_capacity(dp.len());
        let mut cur = leaf_secret.to_vec();
        for _ in dp {
            let node_secret = crypto::derive_secret(&cur, "node")?;
            let kp = crypto::hpke_derive_key_pair(&node_secret)?;
            out.push(PathSecretAndKey {
                path_secret: cur.clone(),
                private_key: kp.private_key,
                public_key: kp.public_key,
            });
            cur = crypto::derive_secret(&cur, "path")?;
        }
        Ok(out)
    }

    pub fn parent_hash_of(&self, node_idx: usize) -> Option<&[u8]> {
        match self.get_node(node_idx)? {
            TreeNode::Parent(p) => Some(p.parent_hash.as_slice()),
            TreeNode::Leaf(l) => l.parent_hash.as_deref(),
        }
    }

    pub fn parent_node_indices(&self) -> Vec<usize> {
        if self.leaf_count == 0 {
            return Vec::new();
        }
        (0..tree_math::node_count(self.leaf_count))
            .filter(|&i| tree_math::is_parent(i) && matches!(self.get_node(i), Some(TreeNode::Parent(_))))
            .collect()
    }
}
