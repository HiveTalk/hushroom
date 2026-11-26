//! Core MLS 1.0 (0x0001) group engine: creation, Welcome join, commits, proposals,
//! PrivateMessage / PublicMessage encrypt & decrypt, former-epoch retention, and rollback safety.

use crate::mls::crypto::{self, CIPHERSUITE_ID};
use crate::mls::extensions::{
    Extension, RequiredCapabilities, DEFAULT_RFC_EXTENSION_TYPES, EXTERNAL_PUB_EXTENSION_TYPE,
    RATCHET_TREE_EXTENSION_TYPE,
};
use crate::mls::framing::{
    encode_sender_into, ContentType, MlsMessage, PrivateMessage, PublicMessage, Sender, SenderType,
    WireFormat, MLS_VERSION_10,
};
use crate::mls::messages::{
    AppDataOp, Commit, EncryptedGroupSecrets, GroupInfo, GroupSecrets, KeyPackageBundle,
    MlsKeyPackage, Proposal, ProposalOrRef, ProposalSummary, UpdatePath, Welcome,
};
use crate::mls::schedule::{
    self, EpochSecrets, GroupContext, KeyNonceGeneration, SecretTree,
    SenderRatchetState,
};
use crate::mls::tls::{TlsEncode, TlsReader, TlsWriter};
use crate::mls::tree::{
    Capabilities, Credential, LeafNode, LeafNodeSource, Lifetime, PathSecretAndKey,
    RatchetTree, TreeNode, UpdatePathNode,
};
use crate::mls::tree_math;
use crate::nostr::relay::now_unix_secs;
use std::collections::{BTreeMap, HashSet};
use thiserror::Error;

const RETAIN_EPOCHS: usize = 5;
const LIFETIME_SKEW_SECS: u64 = 3600;
const LIFETIME_SPAN_SECS: u64 = 84 * 24 * 3600;
const REUSE_GUARD_LEN: usize = 4;
const MAX_SENT_KEYS: usize = 10_000;

#[derive(Debug, Error)]
pub enum GroupError {
    #[error("TLS decode error: {0}")]
    Tls(#[from] crate::mls::tls::TlsError),
    #[error("crypto error: {0}")]
    Crypto(#[from] crate::mls::crypto::MlsCryptoError),
    #[error("commit rejected by policy (sender leaf {sender_leaf})")]
    PolicyRejected {
        sender_leaf: u32,
        proposals: Vec<ProposalSummary>,
    },
    #[error("wrong epoch (msg={msg_epoch}, current={current_epoch})")]
    WrongEpoch { msg_epoch: u64, current_epoch: u64 },
    #[error("stale generation for leaf {leaf_index} gen {generation}")]
    StaleGeneration { leaf_index: u32, generation: u32 },
    #[error("undecryptable: {0}")]
    Undecryptable(String),
    #[error("invalid MLS message or state: {0}")]
    Invalid(String),
}

impl From<schedule::ScheduleError> for GroupError {
    fn from(err: schedule::ScheduleError) -> Self {
        match err {
            schedule::ScheduleError::Crypto(e) => GroupError::Crypto(e),
            schedule::ScheduleError::StaleGeneration {
                leaf_index,
                generation,
                ..
            } => GroupError::StaleGeneration {
                leaf_index,
                generation,
            },
            other => GroupError::Invalid(other.to_string()),
        }
    }
}

pub type KeyScheduleError = crate::mls::schedule::ScheduleError;

#[derive(Clone, Debug)]
pub struct PendingProposal {
    pub proposal: Proposal,
    pub sender_leaf_index: u32,
    pub authenticated_content_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct RetainedEpochReceiverData {
    pub epoch: u64,
    pub sender_data_secret: Vec<u8>,
    pub encryption_secret: Vec<u8>,
    pub exporter_secret: Vec<u8>,
    pub resumption_psk: Vec<u8>,
    pub group_context: GroupContext,
    pub tree_bytes: Vec<u8>,
    pub sender_ratchet_states: BTreeMap<u32, SenderRatchetState>,
    pub skipped_application_secrets: BTreeMap<(u32, u32), Vec<u8>>,
    pub node_secrets: BTreeMap<usize, Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct MlsGroupState {
    pub group_context: GroupContext,
    pub tree_bytes: Vec<u8>,
    pub my_leaf_index: u32,
    pub epoch_secrets: EpochSecrets,
    pub init_secret: Vec<u8>,
    pub signing_private_key: Vec<u8>,
    pub encryption_private_key: Vec<u8>,
    pub interim_transcript_hash: Vec<u8>,
    pub encryption_secret: Vec<u8>,
    pub sender_ratchet_states: BTreeMap<u32, SenderRatchetState>,
    pub path_private_keys: BTreeMap<usize, Vec<u8>>,
    pub pending_proposals: Vec<PendingProposal>,
    pub node_secrets: BTreeMap<usize, Vec<u8>>,
    pub skipped_application_secrets: BTreeMap<(u32, u32), Vec<u8>>,
    pub skipped_handshake_secrets: BTreeMap<(u32, u32), Vec<u8>>,
    pub retained_epochs: Vec<RetainedEpochReceiverData>,
}

#[derive(Clone, Debug)]
pub struct CommitResult {
    pub commit_bytes: Vec<u8>,
    pub welcome_bytes: Option<Vec<u8>>,
    pub group_info_bytes: Option<Vec<u8>>,
    pub framed_commit_bytes: Vec<u8>,
    pub pre_commit_exporter_secret: Vec<u8>,
    pub new_epoch: u64,
}

#[derive(Clone, Debug)]
pub struct DecryptedMessage {
    pub sender_leaf_index: u32,
    pub content_type: ContentType,
    pub content: Vec<u8>,
    pub epoch: u64,
    pub authenticated_data: Vec<u8>,
    pub former_epoch: bool,
    pub commit_proposals: Vec<ProposalSummary>,
    pub removed_self: bool,
    pub new_epoch: u64,
}

pub type CommitPolicyFn<'a> = &'a dyn Fn(u32, Option<&str>, &[ProposalSummary]) -> bool;

#[derive(Clone)]
pub struct MlsGroup {
    pub group_context: GroupContext,
    pub tree: RatchetTree,
    pub my_leaf_index: u32,
    pub epoch_secrets: EpochSecrets,
    pub secret_tree: SecretTree,
    pub init_secret: Vec<u8>,
    pub signing_private_key: Vec<u8>,
    pub encryption_private_key: Vec<u8>,
    pub interim_transcript_hash: Vec<u8>,
    pub path_private_keys: BTreeMap<usize, Vec<u8>>,
    pub pending_proposals: Vec<PendingProposal>,
    pub sent_keys: BTreeMap<u32, KeyNonceGeneration>,
    pub retained_epochs: Vec<RetainedEpochReceiverData>,
    pub known_extension_types: HashSet<u16>,
    pub enforce_lifetimes: bool,
}

impl MlsGroup {
    pub fn group_id(&self) -> &[u8] {
        &self.group_context.group_id
    }

    pub fn epoch(&self) -> u64 {
        self.group_context.epoch
    }

    pub fn extensions(&self) -> &[Extension] {
        &self.group_context.extensions
    }

    pub fn is_local_member(&self) -> bool {
        (self.my_leaf_index as usize) < self.tree.leaf_count
            && self.tree.get_leaf(self.my_leaf_index as usize).is_some()
    }

    pub fn members(&self) -> Vec<(u32, &LeafNode)> {
        (0..self.tree.leaf_count)
            .filter_map(|i| self.tree.get_leaf(i).map(|l| (i as u32, l)))
            .collect()
    }

    pub fn member_identity_hex(&self, leaf_index: u32) -> Option<String> {
        self.tree
            .get_leaf(leaf_index as usize)
            .and_then(|l| l.credential.identity_hex())
    }

    pub fn exporter_secret(
        &self,
        label: &str,
        context: &[u8],
        length: usize,
    ) -> Result<Vec<u8>, GroupError> {
        Ok(schedule::mls_exporter(
            &self.epoch_secrets.exporter_secret,
            label,
            context,
            length,
        )?)
    }

    pub fn former_exporter_secrets(&self) -> BTreeMap<u64, Vec<u8>> {
        self.retained_epochs
            .iter()
            .filter(|r| !r.exporter_secret.is_empty())
            .map(|r| (r.epoch, r.exporter_secret.clone()))
            .collect()
    }

    pub fn create(
        identity: Vec<u8>,
        group_id: Vec<u8>,
        initial_extensions: Vec<Extension>,
        capabilities: Capabilities,
        known_extension_types: HashSet<u16>,
    ) -> Result<Self, GroupError> {
        let sig_kp = crypto::ed25519_generate();
        let enc_kp = crypto::x25519_generate();
        let leaf_node = build_leaf_node(
            enc_kp.public_key,
            sig_kp.public_key,
            identity,
            LeafNodeSource::KeyPackage,
            &sig_kp.private_key,
            None,
            None,
            None,
            capabilities,
            Vec::new(),
            None,
        )?;
        let mut tree = RatchetTree::new(1);
        tree.set_leaf(0, Some(leaf_node));
        let tree_hash = tree.tree_hash().to_vec();
        let group_context = GroupContext {
            version: MLS_VERSION_10,
            cipher_suite: CIPHERSUITE_ID,
            group_id,
            epoch: 0,
            tree_hash,
            confirmed_transcript_hash: Vec::new(),
            extensions: initial_extensions,
        };
        let zero = [0u8; crypto::HASH_LEN];
        let epoch_secrets = schedule::derive_epoch_secrets(
            &group_context.to_tls_bytes(),
            &zero,
            &zero,
            &zero,
        )?;
        let secret_tree = SecretTree::new(&epoch_secrets.encryption_secret, 1);
        let init_secret = epoch_secrets.init_secret.clone();

        Ok(Self {
            group_context,
            tree,
            my_leaf_index: 0,
            epoch_secrets,
            secret_tree,
            init_secret,
            signing_private_key: sig_kp.private_key,
            encryption_private_key: enc_kp.private_key,
            interim_transcript_hash: Vec::new(),
            path_private_keys: BTreeMap::new(),
            pending_proposals: Vec::new(),
            sent_keys: BTreeMap::new(),
            retained_epochs: Vec::new(),
            known_extension_types,
            enforce_lifetimes: true,
        })
    }

    pub fn generate_key_package(
        identity: Vec<u8>,
        capabilities: Capabilities,
        key_package_extensions: Vec<Extension>,
        lifetime: Option<Lifetime>,
    ) -> Result<KeyPackageBundle, GroupError> {
        let init_kp = crypto::x25519_generate();
        let enc_kp = crypto::x25519_generate();
        let sig_kp = crypto::ed25519_generate();

        let leaf_node = build_leaf_node(
            enc_kp.public_key,
            sig_kp.public_key,
            identity,
            LeafNodeSource::KeyPackage,
            &sig_kp.private_key,
            None,
            None,
            None,
            capabilities,
            Vec::new(),
            lifetime,
        )?;
        let mut kp = MlsKeyPackage {
            version: MLS_VERSION_10,
            cipher_suite: CIPHERSUITE_ID,
            init_key: init_kp.public_key,
            leaf_node,
            extensions: key_package_extensions,
            signature: Vec::new(),
        };
        kp.signature = crypto::sign_with_label(&sig_kp.private_key, "KeyPackageTBS", &kp.encode_tbs())?;
        Ok(KeyPackageBundle {
            key_package: kp,
            init_private_key: init_kp.private_key,
            encryption_private_key: enc_kp.private_key,
            signature_private_key: sig_kp.private_key,
        })
    }

    pub fn process_welcome(
        welcome_bytes: &[u8],
        bundle: &KeyPackageBundle,
        external_ratchet_tree: Option<&RatchetTree>,
        known_extension_types: HashSet<u16>,
    ) -> Result<Self, GroupError> {
        let mut r = TlsReader::new(welcome_bytes);
        let msg = MlsMessage::decode_tls(&mut r)?;
        if msg.wire_format != WireFormat::Welcome {
            return Err(GroupError::Invalid("expected Welcome wire format".into()));
        }
        let mut wr = TlsReader::new(&msg.payload);
        let welcome = Welcome::decode_tls(&mut wr)?;
        if welcome.cipher_suite != bundle.key_package.cipher_suite {
            return Err(GroupError::Invalid("Welcome ciphersuite mismatch".into()));
        }

        let my_ref = bundle.key_package.reference();
        let my_secrets = welcome
            .secrets
            .iter()
            .find(|s| s.new_member == my_ref.as_slice())
            .ok_or_else(|| GroupError::Invalid("Welcome has no secrets for our KeyPackage".into()))?;

        let gs_bytes = crypto::decrypt_with_label(
            &bundle.init_private_key,
            "Welcome",
            &welcome.encrypted_group_info,
            &my_secrets.encrypted_group_secrets.kem_output,
            &my_secrets.encrypted_group_secrets.ciphertext,
        )?;
        let mut gsr = TlsReader::new(&gs_bytes);
        let group_secrets = GroupSecrets::decode_tls(&mut gsr)?;

        let psk_secret = [0u8; crypto::HASH_LEN];
        let member_secret = crypto::hkdf_extract(&group_secrets.joiner_secret, &psk_secret);
        let welcome_secret = crypto::derive_secret(&member_secret, "welcome")?;
        let welcome_key = crypto::expand_with_label(&welcome_secret, "key", &[], crypto::AEAD_KEY_LEN)?;
        let welcome_nonce =
            crypto::expand_with_label(&welcome_secret, "nonce", &[], crypto::AEAD_NONCE_LEN)?;

        let group_info_bytes =
            crypto::aead_decrypt(&welcome_key, &welcome_nonce, &[], &welcome.encrypted_group_info)?;
        let mut gir = TlsReader::new(&group_info_bytes);
        let group_info = GroupInfo::decode_tls(&mut gir)?;
        let group_context = group_info.group_context.clone();

        let tree = if let Some(ext) = group_info
            .extensions
            .iter()
            .find(|e| e.extension_type == RATCHET_TREE_EXTENSION_TYPE)
        {
            RatchetTree::decode_tls(&mut TlsReader::new(&ext.extension_data))?
        } else if let Some(ext_tree) = external_ratchet_tree {
            ext_tree.clone()
        } else {
            return Err(GroupError::Invalid("Welcome GroupInfo missing ratchet_tree".into()));
        };

        let my_sig_pub = crypto::ed25519_public_from_private(&bundle.signature_private_key)?;
        let my_leaf_index = (0..tree.leaf_count)
            .find(|&i| {
                tree.get_leaf(i)
                    .is_some_and(|l| l.signature_key == my_sig_pub)
            })
            .ok_or_else(|| GroupError::Invalid("Joiner leaf not found in ratchet tree".into()))?
            as u32;

        let signer_leaf = tree
            .get_leaf(group_info.signer as usize)
            .ok_or_else(|| GroupError::Invalid("Signer leaf is blank in GroupInfo".into()))?;
        if !group_info.verify_signature(&signer_leaf.signature_key) {
            return Err(GroupError::Invalid("Invalid GroupInfo signature".into()));
        }

        if tree.tree_hash().as_slice() != group_context.tree_hash.as_slice() {
            return Err(GroupError::Invalid(
                "GroupInfo tree_hash does not match ratchet_tree".into(),
            ));
        }

        if let Some(reason) = verify_tree_parent_hashes_for_join(&tree) {
            return Err(GroupError::Invalid(format!(
                "GroupInfo ratchet_tree fails parent_hash validation: {reason}"
            )));
        }

        if let Some(req) = RequiredCapabilities::from_extensions(&group_context.extensions) {
            for i in 0..tree.leaf_count {
                if let Some(leaf) = tree.get_leaf(i) {
                    leaf.capabilities
                        .meets_requirements(&req)
                        .map_err(GroupError::Invalid)?;
                }
            }
        }

        let epoch_secrets = schedule::epoch_secrets_from_member_secret(
            &group_context.to_tls_bytes(),
            group_secrets.joiner_secret,
            welcome_secret,
            &member_secret,
        )?;
        let confirmation_tag = compute_confirmation_tag(
            &epoch_secrets.confirmation_key,
            &group_context.confirmed_transcript_hash,
        );
        if !crypto::constant_time_eq(&group_info.confirmation_tag, &confirmation_tag) {
            return Err(GroupError::Invalid(
                "GroupInfo confirmation_tag verification failed".into(),
            ));
        }

        let mut interim_in = TlsWriter::default();
        interim_in.put_bytes(&group_context.confirmed_transcript_hash);
        interim_in.put_opaque_varint(&confirmation_tag);
        let interim_transcript_hash = crypto::sha256(interim_in.as_slice()).to_vec();

        let secret_tree = SecretTree::new(&epoch_secrets.encryption_secret, tree.leaf_count);
        let init_secret = epoch_secrets.init_secret.clone();

        let mut joined = Self {
            group_context,
            tree,
            my_leaf_index,
            epoch_secrets,
            secret_tree,
            init_secret,
            signing_private_key: bundle.signature_private_key.clone(),
            encryption_private_key: bundle.encryption_private_key.clone(),
            interim_transcript_hash,
            path_private_keys: BTreeMap::new(),
            pending_proposals: Vec::new(),
            sent_keys: BTreeMap::new(),
            retained_epochs: Vec::new(),
            known_extension_types,
            enforce_lifetimes: true,
        };

        if let Some(ps) = group_secrets.path_secret {
            if let Some(anc_idx) = joined.direct_path_index_of_ancestor_with(group_info.signer) {
                let full_path = tree_math::direct_path(my_leaf_index as usize, joined.tree.leaf_count);
                if let Some(&node_idx) = full_path.get(anc_idx) {
                    joined.remember_path_keys(node_idx, &ps)?;
                }
            }
        }
        Ok(joined)
    }

    pub fn restore(
        state: MlsGroupState,
        known_extension_types: HashSet<u16>,
    ) -> Result<Self, GroupError> {
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&state.tree_bytes))?;
        let mut secret_tree = SecretTree::new(&state.encryption_secret, tree.leaf_count);
        secret_tree.import_state(
            state.node_secrets,
            state.sender_ratchet_states,
            state.skipped_application_secrets,
            state.skipped_handshake_secrets,
        );
        Ok(Self {
            group_context: state.group_context,
            tree,
            my_leaf_index: state.my_leaf_index,
            epoch_secrets: state.epoch_secrets,
            secret_tree,
            init_secret: state.init_secret,
            signing_private_key: state.signing_private_key,
            encryption_private_key: state.encryption_private_key,
            interim_transcript_hash: state.interim_transcript_hash,
            path_private_keys: state.path_private_keys,
            pending_proposals: state.pending_proposals,
            sent_keys: BTreeMap::new(),
            retained_epochs: state.retained_epochs,
            known_extension_types,
            enforce_lifetimes: true,
        })
    }

    pub fn save_state(&self) -> MlsGroupState {
        MlsGroupState {
            group_context: self.group_context.clone(),
            tree_bytes: self.tree.to_tls_bytes(),
            my_leaf_index: self.my_leaf_index,
            epoch_secrets: self.epoch_secrets.clone(),
            init_secret: self.init_secret.clone(),
            signing_private_key: self.signing_private_key.clone(),
            encryption_private_key: self.encryption_private_key.clone(),
            interim_transcript_hash: self.interim_transcript_hash.clone(),
            encryption_secret: self.epoch_secrets.encryption_secret.clone(),
            sender_ratchet_states: self.secret_tree.sender_states().clone(),
            path_private_keys: self.path_private_keys.clone(),
            pending_proposals: self.pending_proposals.clone(),
            node_secrets: self.secret_tree.node_secrets().clone(),
            skipped_application_secrets: self.secret_tree.skipped_app().clone(),
            skipped_handshake_secrets: self.secret_tree.skipped_hs().clone(),
            retained_epochs: self.retained_epochs.clone(),
        }
    }

    fn capture_retained_epoch(&self) -> RetainedEpochReceiverData {
        RetainedEpochReceiverData {
            epoch: self.group_context.epoch,
            sender_data_secret: self.epoch_secrets.sender_data_secret.clone(),
            encryption_secret: self.epoch_secrets.encryption_secret.clone(),
            exporter_secret: self.epoch_secrets.exporter_secret.clone(),
            resumption_psk: self.epoch_secrets.resumption_psk.clone(),
            group_context: self.group_context.clone(),
            tree_bytes: self.tree.to_tls_bytes(),
            sender_ratchet_states: self.secret_tree.sender_states().clone(),
            skipped_application_secrets: self.secret_tree.skipped_app().clone(),
            node_secrets: self.secret_tree.node_secrets().clone(),
        }
    }

    fn push_retained_epoch(&mut self, retained: RetainedEpochReceiverData) {
        self.retained_epochs.retain(|r| r.epoch != retained.epoch);
        self.retained_epochs.push(retained);
        while self.retained_epochs.len() > RETAIN_EPOCHS {
            self.retained_epochs.remove(0);
        }
    }

    fn remember_path_keys(
        &mut self,
        from_node_index: usize,
        path_secret: &[u8],
    ) -> Result<(), GroupError> {
        let full_path = tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count);
        let Some(start) = full_path.iter().position(|&n| n == from_node_index) else {
            return Ok(());
        };
        let mut secret = path_secret.to_vec();
        for &node_idx in &full_path[start..] {
            let node_secret = crypto::derive_secret(&secret, "node")?;
            let kp = crypto::hpke_derive_key_pair(&node_secret)?;
            self.path_private_keys.insert(node_idx, kp.private_key);
            secret = crypto::derive_secret(&secret, "path")?;
        }
        let path_set: HashSet<usize> = full_path.into_iter().collect();
        self.path_private_keys.retain(|k, _| path_set.contains(k));
        Ok(())
    }

    fn direct_path_index_of_ancestor_with(&self, other_leaf: u32) -> Option<usize> {
        let my_dp = tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count);
        let other_dp = tree_math::direct_path(other_leaf as usize, self.tree.leaf_count);
        my_dp.iter().position(|n| other_dp.contains(n))
    }

    pub fn propose_add(&mut self, key_package_bytes: &[u8]) -> Result<(), GroupError> {
        let mut r = TlsReader::new(key_package_bytes);
        let kp = MlsKeyPackage::decode_tls(&mut r)?;
        if !kp.verify_signature() {
            return Err(GroupError::Invalid("Invalid KeyPackage signature".into()));
        }
        self.pending_proposals.push(PendingProposal {
            proposal: Proposal::Add { key_package: kp },
            sender_leaf_index: self.my_leaf_index,
            authenticated_content_bytes: None,
        });
        Ok(())
    }

    pub fn propose_remove(&mut self, target_leaf_index: u32) -> Result<(), GroupError> {
        if target_leaf_index == self.my_leaf_index {
            return Err(GroupError::Invalid("use SelfRemove instead of Remove for own leaf".into()));
        }
        if (target_leaf_index as usize) >= self.tree.leaf_count
            || self.tree.get_leaf(target_leaf_index as usize).is_none()
        {
            return Err(GroupError::Invalid("Remove target leaf is invalid or blank".into()));
        }
        self.pending_proposals.push(PendingProposal {
            proposal: Proposal::Remove {
                removed_leaf_index: target_leaf_index,
            },
            sender_leaf_index: self.my_leaf_index,
            authenticated_content_bytes: None,
        });
        Ok(())
    }

    pub fn propose_group_context_extensions(&mut self, extensions: Vec<Extension>) {
        self.pending_proposals.push(PendingProposal {
            proposal: Proposal::GroupContextExtensions { extensions },
            sender_leaf_index: self.my_leaf_index,
            authenticated_content_bytes: None,
        });
    }

    pub fn commit(&mut self, commit_exporter_label: Option<(&str, &[u8])>) -> Result<CommitResult, GroupError> {
        let retained_for_this_epoch = self.capture_retained_epoch();
        let proposals = self.pending_proposals.clone();
        let pre_commit_exporter_secret = if let Some((lbl, ctx)) = commit_exporter_label {
            self.exporter_secret(lbl, ctx, 32)?
        } else {
            Vec::new()
        };
        let pre_commit_extensions = self.group_context.extensions.clone();

        let proposal_or_refs: Vec<ProposalOrRef> = proposals
            .iter()
            .map(|pending| {
                if pending.sender_leaf_index == self.my_leaf_index {
                    ProposalOrRef::Inline(pending.proposal.clone())
                } else {
                    let ref_val = pending
                        .authenticated_content_bytes
                        .clone()
                        .unwrap_or_else(|| pending.proposal.to_tls_bytes());
                    ProposalOrRef::Reference(
                        crypto::ref_hash("MLS 1.0 Proposal Reference", &ref_val).to_vec(),
                    )
                }
            })
            .collect();

        let needs_path = proposals.is_empty()
            || proposals
                .iter()
                .any(|p| !matches!(p.proposal, Proposal::SelfRemove));

        // Apply Updates/Removes before Adds (RFC 9420 §12.4.2)
        let mut adds = Vec::new();
        let mut app_updates = Vec::new();
        for p in &proposals {
            match &p.proposal {
                Proposal::Add { .. } => adds.push(p.proposal.clone()),
                Proposal::AppDataUpdate { component_id, op } => {
                    app_updates.push((*component_id, op.clone()));
                }
                other => self.apply_proposal(other, p.sender_leaf_index)?,
            }
        }
        self.apply_app_data_updates(&app_updates)?;
        let mut added_members = Vec::new();
        for add in adds {
            if let Proposal::Add { key_package } = add {
                let leaf_idx = self.apply_proposal_add(&key_package)?;
                added_members.push((leaf_idx, key_package));
            }
        }
        self.enforce_required_capabilities()?;

        let leaf_secret = crypto::random_bytes(crypto::HASH_LEN);
        let path_secrets = self
            .tree
            .derive_path_secrets(self.my_leaf_index as usize, &leaf_secret)?;
        if needs_path && !path_secrets.is_empty() {
            let full_path = tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count);
            let path_set: HashSet<usize> = full_path.iter().copied().collect();
            self.path_private_keys.retain(|k, _| path_set.contains(k));
            for (i, &node_idx) in full_path.iter().enumerate() {
                if let Some(ps) = path_secrets.get(i) {
                    self.path_private_keys
                        .insert(node_idx, ps.private_key.clone());
                }
            }
        }

        let new_leaf_indices: HashSet<usize> =
            added_members.iter().map(|(l, _)| *l as usize).collect();

        let update_path = if needs_path {
            let (f_dp, f_cp) = self.tree.filtered_direct_path(self.my_leaf_index as usize);
            let dp = tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count);
            let filtered_ps: Vec<&PathSecretAndKey> = dp
                .iter()
                .enumerate()
                .filter_map(|(i, d)| f_dp.contains(d).then_some(&path_secrets[i]))
                .collect();

            let pre_update_siblings = self.capture_pre_update_sibling_hashes(self.my_leaf_index as usize);
            let staged_nodes: Vec<UpdatePathNode> = filtered_ps
                .iter()
                .map(|pk| UpdatePathNode {
                    encryption_key: pk.public_key.clone(),
                    encrypted_path_secret: Vec::new(),
                })
                .collect();
            self.tree
                .apply_update_path(self.my_leaf_index as usize, &staged_nodes)
                .map_err(GroupError::Invalid)?;

            let (parent_hashes, leaf_parent_hash) =
                compute_sender_parent_hashes(&self.tree, self.my_leaf_index as usize, &pre_update_siblings)?;
            for &node_idx in &f_dp {
                if let Some(TreeNode::Parent(mut pn)) = self.tree.get_node(node_idx).cloned() {
                    pn.parent_hash = parent_hashes.get(&node_idx).cloned().unwrap_or_default();
                    self.tree.set_parent(node_idx, Some(pn));
                }
            }

            let new_enc_kp = crypto::x25519_generate();
            let prev_leaf = self.tree.get_leaf(self.my_leaf_index as usize).cloned();
            let sig_pub = crypto::ed25519_public_from_private(&self.signing_private_key)?;
            let new_leaf = build_leaf_node(
                new_enc_kp.public_key,
                sig_pub,
                prev_leaf
                    .as_ref()
                    .and_then(|l| match &l.credential {
                        Credential::Basic(b) => Some(b.clone()),
                        _ => None,
                    })
                    .unwrap_or_default(),
                LeafNodeSource::Commit,
                &self.signing_private_key,
                Some(&self.group_context.group_id),
                Some(self.my_leaf_index),
                Some(leaf_parent_hash),
                prev_leaf
                    .as_ref()
                    .map(|l| l.capabilities.clone())
                    .unwrap_or_default(),
                prev_leaf.map(|l| l.extensions).unwrap_or_default(),
                None,
            )?;
            self.encryption_private_key = new_enc_kp.private_key;
            self.tree.set_leaf(self.my_leaf_index as usize, Some(new_leaf.clone()));

            let mut path_ctx = self.group_context.clone();
            path_ctx.epoch += 1;
            path_ctx.tree_hash = self.tree.tree_hash().to_vec();
            let path_enc_ctx_bytes = path_ctx.to_tls_bytes();

            let mut path_nodes = Vec::with_capacity(filtered_ps.len());
            for ((staged, &copath_node), ps) in
                staged_nodes.into_iter().zip(&f_cp).zip(filtered_ps)
            {
                let res_nodes: Vec<usize> = self
                    .tree
                    .resolution(copath_node)
                    .into_iter()
                    .filter(|&rn| {
                        !(tree_math::is_leaf(rn)
                            && new_leaf_indices.contains(&tree_math::node_to_leaf(rn)))
                    })
                    .collect();
                let mut encrypted_secrets = Vec::with_capacity(res_nodes.len());
                for rn in res_nodes {
                    if let Some(node) = self.tree.get_node(rn) {
                        let recip_pub = match node {
                            TreeNode::Leaf(l) => &l.encryption_key,
                            TreeNode::Parent(p) => &p.encryption_key,
                        };
                        let ct = crypto::encrypt_with_label(
                            recip_pub,
                            "UpdatePathNode",
                            &path_enc_ctx_bytes,
                            &ps.path_secret,
                        )?;
                        encrypted_secrets.push(ct);
                    }
                }
                path_nodes.push(UpdatePathNode {
                    encryption_key: staged.encryption_key,
                    encrypted_path_secret: encrypted_secrets,
                });
            }

            Some(UpdatePath {
                leaf_node: new_leaf,
                nodes: path_nodes,
            })
        } else {
            None
        };

        let commit = Commit {
            proposals: proposal_or_refs,
            update_path: update_path.clone(),
        };
        let commit_bytes = commit.to_tls_bytes();

        let commit_secret = if update_path.is_none() {
            vec![0u8; crypto::HASH_LEN]
        } else if let Some(last) = path_secrets.last() {
            crypto::derive_secret(&last.path_secret, "path")?
        } else {
            leaf_secret
        };

        let new_tree_hash = self.tree.tree_hash().to_vec();
        let old_epoch = self.group_context.epoch;
        let pre_commit_gid = self.group_context.group_id.clone();
        let committer_leaf = self.my_leaf_index;
        let mut pre_commit_ctx = self.group_context.clone();
        pre_commit_ctx.extensions = pre_commit_extensions;
        let pre_commit_ctx_bytes = pre_commit_ctx.to_tls_bytes();
        let pre_commit_membership_key = self.epoch_secrets.membership_key.clone();

        let commit_tbs = build_commit_framed_content_tbs(
            &pre_commit_gid,
            old_epoch,
            committer_leaf,
            &commit_bytes,
            &pre_commit_ctx_bytes,
            WireFormat::PublicMessage,
        );
        let commit_sig =
            crypto::sign_with_label(&self.signing_private_key, "FramedContentTBS", &commit_tbs)?;

        let conf_hash_input = build_confirmed_transcript_hash_input(
            &commit,
            committer_leaf,
            &pre_commit_gid,
            old_epoch,
            &commit_sig,
            WireFormat::PublicMessage,
        );
        let mut conf_w = TlsWriter::default();
        conf_w.put_bytes(&self.interim_transcript_hash);
        conf_w.put_bytes(&conf_hash_input);
        let new_confirmed_transcript_hash = crypto::sha256(conf_w.as_slice()).to_vec();

        self.group_context.epoch = old_epoch + 1;
        self.group_context.tree_hash = new_tree_hash;
        self.group_context.confirmed_transcript_hash = new_confirmed_transcript_hash.clone();

        let psk_secret = [0u8; crypto::HASH_LEN];
        self.epoch_secrets = schedule::derive_epoch_secrets(
            &self.group_context.to_tls_bytes(),
            &commit_secret,
            &self.init_secret,
            &psk_secret,
        )?;
        self.init_secret = self.epoch_secrets.init_secret.clone();
        self.secret_tree =
            SecretTree::new(&self.epoch_secrets.encryption_secret, self.tree.leaf_count);
        self.push_retained_epoch(retained_for_this_epoch);

        let confirmation_tag = compute_confirmation_tag(
            &self.epoch_secrets.confirmation_key,
            &new_confirmed_transcript_hash,
        );
        let mut interim_w = TlsWriter::default();
        interim_w.put_bytes(&new_confirmed_transcript_hash);
        interim_w.put_opaque_varint(&confirmation_tag);
        self.interim_transcript_hash = crypto::sha256(interim_w.as_slice()).to_vec();

        let welcome_bytes = if !added_members.is_empty() {
            Some(self.build_welcome(&added_members, &path_secrets, &confirmation_tag)?)
        } else {
            None
        };

        self.pending_proposals.clear();
        self.sent_keys.clear();

        let framed_commit_bytes = frame_public_message_commit(
            &pre_commit_gid,
            old_epoch,
            committer_leaf,
            &commit_bytes,
            &confirmation_tag,
            &commit_sig,
            &pre_commit_membership_key,
            &commit_tbs,
        );

        Ok(CommitResult {
            commit_bytes,
            welcome_bytes,
            group_info_bytes: None,
            framed_commit_bytes,
            pre_commit_exporter_secret,
            new_epoch: self.group_context.epoch,
        })
    }

    fn build_welcome(
        &self,
        added: &[(u32, MlsKeyPackage)],
        committer_path_secrets: &[PathSecretAndKey],
        confirmation_tag: &[u8],
    ) -> Result<Vec<u8>, GroupError> {
        let rt_ext = Extension {
            extension_type: RATCHET_TREE_EXTENSION_TYPE,
            extension_data: self.tree.to_tls_bytes(),
        };
        let mut gi = GroupInfo {
            group_context: self.group_context.clone(),
            extensions: vec![rt_ext],
            confirmation_tag: confirmation_tag.to_vec(),
            signer: self.my_leaf_index,
            signature: Vec::new(),
        };
        gi.signature =
            crypto::sign_with_label(&self.signing_private_key, "GroupInfoTBS", &gi.encode_tbs())?;

        let welcome_key = crypto::expand_with_label(
            &self.epoch_secrets.welcome_secret,
            "key",
            &[],
            crypto::AEAD_KEY_LEN,
        )?;
        let welcome_nonce = crypto::expand_with_label(
            &self.epoch_secrets.welcome_secret,
            "nonce",
            &[],
            crypto::AEAD_NONCE_LEN,
        )?;
        let encrypted_group_info =
            crypto::aead_encrypt(&welcome_key, &welcome_nonce, &[], &gi.to_tls_bytes())?;

        let mut secrets = Vec::with_capacity(added.len());
        for (leaf_idx, kp) in added {
            let ps = self
                .direct_path_index_of_ancestor_with(*leaf_idx)
                .and_then(|idx| committer_path_secrets.get(idx))
                .map(|p| p.path_secret.clone());
            let gs = GroupSecrets {
                joiner_secret: self.epoch_secrets.joiner_secret.clone(),
                path_secret: ps,
                psks: Vec::new(),
            };
            let hpke_ct = crypto::encrypt_with_label(
                &kp.init_key,
                "Welcome",
                &encrypted_group_info,
                &gs.to_tls_bytes(),
            )?;
            secrets.push(EncryptedGroupSecrets {
                new_member: kp.reference().to_vec(),
                encrypted_group_secrets: hpke_ct,
            });
        }

        let welcome = Welcome {
            cipher_suite: CIPHERSUITE_ID,
            secrets,
            encrypted_group_info,
        };
        Ok(MlsMessage {
            version: MLS_VERSION_10,
            wire_format: WireFormat::Welcome,
            payload: welcome.to_tls_bytes(),
        }
        .to_tls_bytes())
    }

    pub fn encrypt(
        &mut self,
        plaintext: &[u8],
        authenticated_data: &[u8],
    ) -> Result<Vec<u8>, GroupError> {
        if self.sent_keys.len() > MAX_SENT_KEYS {
            let excess = self.sent_keys.len() - MAX_SENT_KEYS;
            let keys: Vec<u32> = self.sent_keys.keys().take(excess).copied().collect();
            for k in keys {
                self.sent_keys.remove(&k);
            }
        }
        let kng = self
            .secret_tree
            .next_application_key_nonce(self.my_leaf_index)?;
        self.sent_keys.insert(kng.generation, kng.clone());

        let reuse_guard = crypto::random_bytes(REUSE_GUARD_LEN);
        let mut guarded_nonce = kng.nonce.clone();
        for i in 0..REUSE_GUARD_LEN {
            guarded_nonce[i] ^= reuse_guard[i];
        }

        let tbs = build_app_framed_content_tbs(
            &self.group_context.group_id,
            self.group_context.epoch,
            self.my_leaf_index,
            authenticated_data,
            plaintext,
            &self.group_context,
        );
        let signature =
            crypto::sign_with_label(&self.signing_private_key, "FramedContentTBS", &tbs)?;

        let mut pmc = TlsWriter::default();
        pmc.put_opaque_varint(plaintext);
        pmc.put_opaque_varint(&signature);
        let content_aad = build_private_content_aad(
            &self.group_context.group_id,
            self.group_context.epoch,
            ContentType::Application,
            authenticated_data,
        );
        let ciphertext = crypto::aead_encrypt(&kng.key, &guarded_nonce, &content_aad, pmc.as_slice())?;

        let mut sender_data = TlsWriter::with_capacity(12);
        sender_data.put_u32(self.my_leaf_index);
        sender_data.put_u32(kng.generation);
        sender_data.put_bytes(&reuse_guard);

        let sample = &ciphertext[..ciphertext.len().min(crypto::HASH_LEN)];
        let sd_key = crypto::expand_with_label(
            &self.epoch_secrets.sender_data_secret,
            "key",
            sample,
            crypto::AEAD_KEY_LEN,
        )?;
        let sd_nonce = crypto::expand_with_label(
            &self.epoch_secrets.sender_data_secret,
            "nonce",
            sample,
            crypto::AEAD_NONCE_LEN,
        )?;
        let sd_aad = build_sender_data_aad(
            &self.group_context.group_id,
            self.group_context.epoch,
            ContentType::Application,
        );
        let encrypted_sender_data =
            crypto::aead_encrypt(&sd_key, &sd_nonce, &sd_aad, sender_data.as_slice())?;

        let pm = PrivateMessage {
            group_id: self.group_context.group_id.clone(),
            epoch: self.group_context.epoch,
            content_type: ContentType::Application,
            authenticated_data: authenticated_data.to_vec(),
            encrypted_sender_data,
            ciphertext,
        };
        Ok(MlsMessage::from_private_message(&pm).to_tls_bytes())
    }

    pub fn process(
        &mut self,
        mls_bytes: &[u8],
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let mut r = TlsReader::new(mls_bytes);
        let msg = MlsMessage::decode_tls(&mut r)?;
        match msg.wire_format {
            WireFormat::PrivateMessage => self.process_private_message(&msg.payload, policy),
            WireFormat::PublicMessage => self.process_public_message(&msg.payload, policy),
            wf => Err(GroupError::Invalid(format!("unexpected wire format {wf:?}"))),
        }
    }

    fn process_private_message(
        &mut self,
        payload: &[u8],
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let pm = PrivateMessage::decode_tls(&mut TlsReader::new(payload))?;
        if pm.group_id != self.group_context.group_id {
            return Err(GroupError::Invalid("group_id mismatch".into()));
        }
        if pm.epoch > self.group_context.epoch {
            return Err(GroupError::WrongEpoch {
                msg_epoch: pm.epoch,
                current_epoch: self.group_context.epoch,
            });
        }
        if pm.epoch < self.group_context.epoch {
            if pm.content_type != ContentType::Application {
                return Err(GroupError::WrongEpoch {
                    msg_epoch: pm.epoch,
                    current_epoch: self.group_context.epoch,
                });
            }
            return self.decrypt_former_epoch(&pm);
        }

        let (sender_leaf, pmc_plain) = open_private_message(
            &pm,
            &self.epoch_secrets.sender_data_secret,
            &self.tree,
            &mut self.secret_tree,
            Some((self.my_leaf_index, &mut self.sent_keys)),
        )?;

        let mut pr = TlsReader::new(&pmc_plain);
        match pm.content_type {
            ContentType::Application => {
                let app_data = pr.read_opaque_varint()?;
                let signature = pr.read_opaque_varint()?;
                while pr.has_remaining() {
                    if pr.read_u8()? != 0 {
                        return Err(GroupError::Invalid("non-zero PrivateMessageContent padding".into()));
                    }
                }
                let leaf = self
                    .tree
                    .get_leaf(sender_leaf as usize)
                    .ok_or_else(|| GroupError::Invalid("sender leaf blank".into()))?;
                let tbs = build_app_framed_content_tbs(
                    &pm.group_id,
                    pm.epoch,
                    sender_leaf,
                    &pm.authenticated_data,
                    &app_data,
                    &self.group_context,
                );
                if !crypto::verify_with_label(&leaf.signature_key, "FramedContentTBS", &tbs, &signature)
                {
                    return Err(GroupError::Undecryptable(
                        "Invalid FramedContentTBS signature on application message".into(),
                    ));
                }
                Ok(DecryptedMessage {
                    sender_leaf_index: sender_leaf,
                    content_type: ContentType::Application,
                    content: app_data,
                    epoch: pm.epoch,
                    authenticated_data: pm.authenticated_data,
                    former_epoch: false,
                    commit_proposals: Vec::new(),
                    removed_self: false,
                    new_epoch: self.group_context.epoch,
                })
            }
            ContentType::Commit => {
                let commit = Commit::decode_tls(&mut pr)?;
                let commit_bytes = commit.to_tls_bytes();
                let signature = pr.read_opaque_varint()?;
                let confirmation_tag = pr.read_opaque_varint()?;
                while pr.has_remaining() {
                    if pr.read_u8()? != 0 {
                        return Err(GroupError::Invalid("non-zero commit padding".into()));
                    }
                }
                self.process_commit_with_rollback(
                    &commit_bytes,
                    sender_leaf,
                    &confirmation_tag,
                    &signature,
                    WireFormat::PrivateMessage,
                    policy,
                )
            }
            ContentType::Proposal => {
                let proposal = Proposal::decode_tls(&mut pr)?;
                let proposal_bytes = proposal.to_tls_bytes();
                let signature = pr.read_opaque_varint()?;
                while pr.has_remaining() {
                    if pr.read_u8()? != 0 {
                        return Err(GroupError::Invalid("non-zero proposal padding".into()));
                    }
                }
                if !matches!(proposal, Proposal::SelfRemove) {
                    return Err(GroupError::Invalid(
                        "Only SelfRemove accepted as standalone PrivateMessage proposal".into(),
                    ));
                }
                let leaf = self
                    .tree
                    .get_leaf(sender_leaf as usize)
                    .ok_or_else(|| GroupError::Invalid("sender leaf blank".into()))?;
                let tbs = build_proposal_framed_content_tbs(
                    &pm.group_id,
                    pm.epoch,
                    Sender {
                        sender_type: SenderType::Member,
                        leaf_index: sender_leaf,
                    },
                    &pm.authenticated_data,
                    &proposal_bytes,
                    &self.group_context,
                    WireFormat::PrivateMessage,
                );
                if !crypto::verify_with_label(&leaf.signature_key, "FramedContentTBS", &tbs, &signature)
                {
                    return Err(GroupError::Undecryptable("Invalid proposal signature".into()));
                }
                let ac = build_authenticated_proposal_content(
                    WireFormat::PrivateMessage,
                    &pm.group_id,
                    pm.epoch,
                    Sender {
                        sender_type: SenderType::Member,
                        leaf_index: sender_leaf,
                    },
                    &pm.authenticated_data,
                    &proposal_bytes,
                    &signature,
                );
                self.pending_proposals.push(PendingProposal {
                    proposal,
                    sender_leaf_index: sender_leaf,
                    authenticated_content_bytes: Some(ac),
                });
                Ok(DecryptedMessage {
                    sender_leaf_index: sender_leaf,
                    content_type: ContentType::Proposal,
                    content: proposal_bytes,
                    epoch: pm.epoch,
                    authenticated_data: pm.authenticated_data,
                    former_epoch: false,
                    commit_proposals: Vec::new(),
                    removed_self: false,
                    new_epoch: self.group_context.epoch,
                })
            }
        }
    }

    fn process_public_message(
        &mut self,
        payload: &[u8],
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let pm = PublicMessage::decode_tls(&mut TlsReader::new(payload))?;
        if pm.group_id != self.group_context.group_id {
            return Err(GroupError::Invalid("group_id mismatch".into()));
        }
        if pm.epoch != self.group_context.epoch {
            return Err(GroupError::WrongEpoch {
                msg_epoch: pm.epoch,
                current_epoch: self.group_context.epoch,
            });
        }
        match pm.content_type {
            ContentType::Commit => {
                let tag = pm.confirmation_tag.clone().ok_or_else(|| {
                    GroupError::Invalid("PublicMessage commit missing confirmation_tag".into())
                })?;
                if pm.sender.sender_type == SenderType::Member {
                    let mtag = pm.membership_tag.as_deref().ok_or_else(|| {
                        GroupError::Invalid("PublicMessage commit missing membership_tag".into())
                    })?;
                    let tbs = build_commit_framed_content_tbs(
                        &pm.group_id,
                        pm.epoch,
                        pm.sender.leaf_index,
                        &pm.content,
                        &self.group_context.to_tls_bytes(),
                        WireFormat::PublicMessage,
                    );
                    let mut tbm = TlsWriter::default();
                    tbm.put_bytes(&tbs);
                    tbm.put_opaque_varint(&pm.signature);
                    tbm.put_opaque_varint(&tag);
                    let expected_mtag =
                        crypto::hmac_sha256(&self.epoch_secrets.membership_key, tbm.as_slice());
                    if !crypto::constant_time_eq(mtag, &expected_mtag) {
                        return Err(GroupError::Undecryptable("Invalid membership_tag".into()));
                    }
                }
                let sender_leaf = match pm.sender.sender_type {
                    SenderType::NewMemberCommit => (0..self.tree.leaf_count)
                        .find(|&i| self.tree.get_leaf(i).is_none())
                        .unwrap_or(self.tree.leaf_count) as u32,
                    _ => pm.sender.leaf_index,
                };
                self.process_commit_with_rollback(
                    &pm.content,
                    sender_leaf,
                    &tag,
                    &pm.signature,
                    WireFormat::PublicMessage,
                    policy,
                )
            }
            ContentType::Proposal => {
                if pm.sender.sender_type != SenderType::Member {
                    return Err(GroupError::Invalid(
                        "Standalone proposals from non-members not supported".into(),
                    ));
                }
                let leaf = self
                    .tree
                    .get_leaf(pm.sender.leaf_index as usize)
                    .ok_or_else(|| GroupError::Invalid("sender leaf blank".into()))?;
                let tbs = build_proposal_framed_content_tbs(
                    &pm.group_id,
                    pm.epoch,
                    pm.sender,
                    &pm.authenticated_data,
                    &pm.content,
                    &self.group_context,
                    WireFormat::PublicMessage,
                );
                if !crypto::verify_with_label(
                    &leaf.signature_key,
                    "FramedContentTBS",
                    &tbs,
                    &pm.signature,
                ) {
                    return Err(GroupError::Undecryptable("Invalid proposal signature".into()));
                }
                let mtag = pm.membership_tag.as_deref().ok_or_else(|| {
                    GroupError::Invalid("PublicMessage proposal missing membership_tag".into())
                })?;
                let mut tbm = TlsWriter::default();
                tbm.put_bytes(&tbs);
                tbm.put_opaque_varint(&pm.signature);
                let expected = crypto::hmac_sha256(&self.epoch_secrets.membership_key, tbm.as_slice());
                if !crypto::constant_time_eq(mtag, &expected) {
                    return Err(GroupError::Undecryptable("Invalid proposal membership_tag".into()));
                }
                let proposal = Proposal::decode_tls(&mut TlsReader::new(&pm.content))?;
                let ac = build_authenticated_proposal_content(
                    WireFormat::PublicMessage,
                    &pm.group_id,
                    pm.epoch,
                    pm.sender,
                    &pm.authenticated_data,
                    &pm.content,
                    &pm.signature,
                );
                self.pending_proposals.push(PendingProposal {
                    proposal,
                    sender_leaf_index: pm.sender.leaf_index,
                    authenticated_content_bytes: Some(ac),
                });
                Ok(DecryptedMessage {
                    sender_leaf_index: pm.sender.leaf_index,
                    content_type: ContentType::Proposal,
                    content: pm.content,
                    epoch: pm.epoch,
                    authenticated_data: pm.authenticated_data,
                    former_epoch: false,
                    commit_proposals: Vec::new(),
                    removed_self: false,
                    new_epoch: self.group_context.epoch,
                })
            }
            ContentType::Application => Err(GroupError::Invalid(
                "public application messages not allowed".into(),
            )),
        }
    }

    fn decrypt_former_epoch(&mut self, pm: &PrivateMessage) -> Result<DecryptedMessage, GroupError> {
        let idx = self
            .retained_epochs
            .iter()
            .position(|r| r.epoch == pm.epoch)
            .ok_or(GroupError::WrongEpoch {
                msg_epoch: pm.epoch,
                current_epoch: self.group_context.epoch,
            })?;
        let ret = &mut self.retained_epochs[idx];
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&ret.tree_bytes))?;
        let mut st = SecretTree::new(&ret.encryption_secret, tree.leaf_count);
        st.import_state(
            ret.node_secrets.clone(),
            ret.sender_ratchet_states.clone(),
            ret.skipped_application_secrets.clone(),
            BTreeMap::new(),
        );
        let (sender_leaf, pmc_plain) =
            open_private_message(pm, &ret.sender_data_secret, &tree, &mut st, None)?;
        let mut pr = TlsReader::new(&pmc_plain);
        let app_data = pr.read_opaque_varint()?;
        let signature = pr.read_opaque_varint()?;
        while pr.has_remaining() {
            if pr.read_u8()? != 0 {
                return Err(GroupError::Invalid("non-zero padding".into()));
            }
        }
        let leaf = tree
            .get_leaf(sender_leaf as usize)
            .ok_or_else(|| GroupError::Invalid("former sender leaf blank".into()))?;
        let tbs = build_app_framed_content_tbs(
            &pm.group_id,
            pm.epoch,
            sender_leaf,
            &pm.authenticated_data,
            &app_data,
            &ret.group_context,
        );
        if !crypto::verify_with_label(&leaf.signature_key, "FramedContentTBS", &tbs, &signature) {
            return Err(GroupError::Undecryptable("Invalid former-epoch signature".into()));
        }
        ret.sender_ratchet_states = st.sender_states().clone();
        ret.skipped_application_secrets = st.skipped_app().clone();
        ret.node_secrets = st.node_secrets().clone();
        Ok(DecryptedMessage {
            sender_leaf_index: sender_leaf,
            content_type: ContentType::Application,
            content: app_data,
            epoch: pm.epoch,
            authenticated_data: pm.authenticated_data.clone(),
            former_epoch: true,
            commit_proposals: Vec::new(),
            removed_self: false,
            new_epoch: self.group_context.epoch,
        })
    }

    fn process_commit_with_rollback(
        &mut self,
        commit_bytes: &[u8],
        sender_leaf: u32,
        confirmation_tag: &[u8],
        signature: &[u8],
        wire_format: WireFormat,
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let backup = self.clone();
        match self.process_commit_inner(
            commit_bytes,
            sender_leaf,
            confirmation_tag,
            signature,
            wire_format,
            policy,
        ) {
            Ok(res) => Ok(res),
            Err(e) => {
                *self = backup;
                Err(e)
            }
        }
    }

    fn process_commit_inner(
        &mut self,
        commit_bytes: &[u8],
        sender_leaf: u32,
        confirmation_tag: &[u8],
        signature: &[u8],
        wire_format: WireFormat,
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let retained_for_this_epoch = self.capture_retained_epoch();
        let commit = Commit::decode_tls(&mut TlsReader::new(commit_bytes))?;
        let is_external = commit.proposals.iter().any(|p| {
            matches!(
                p,
                ProposalOrRef::Inline(Proposal::ExternalInit { .. })
            )
        });
        if is_external {
            if (sender_leaf as usize) > self.tree.leaf_count {
                return Err(GroupError::Invalid("external sender leaf out of bounds".into()));
            }
        } else {
            let sender_leaf_ref = self
                .tree
                .get_leaf(sender_leaf as usize)
                .ok_or_else(|| GroupError::Invalid("commit sender leaf is blank".into()))?;
            if signature.is_empty() {
                return Err(GroupError::Invalid("commit signature missing".into()));
            }
            let tbs = build_commit_framed_content_tbs(
                &self.group_context.group_id,
                self.group_context.epoch,
                sender_leaf,
                commit_bytes,
                &self.group_context.to_tls_bytes(),
                wire_format,
            );
            if !crypto::verify_with_label(
                &sender_leaf_ref.signature_key,
                "FramedContentTBS",
                &tbs,
                signature,
            ) {
                return Err(GroupError::Undecryptable("Invalid commit FramedContentTBS signature".into()));
            }
        }

        let mut resolved = Vec::with_capacity(commit.proposals.len());
        for pr in &commit.proposals {
            match pr {
                ProposalOrRef::Inline(p) => resolved.push(PendingProposal {
                    proposal: p.clone(),
                    sender_leaf_index: sender_leaf,
                    authenticated_content_bytes: None,
                }),
                ProposalOrRef::Reference(ref_hash) => {
                    let found = self
                        .pending_proposals
                        .iter()
                        .find(|p| {
                            let val = p
                                .authenticated_content_bytes
                                .clone()
                                .unwrap_or_else(|| p.proposal.to_tls_bytes());
                            crypto::ref_hash("MLS 1.0 Proposal Reference", &val).as_slice()
                                == ref_hash.as_slice()
                        })
                        .cloned()
                        .ok_or_else(|| {
                            GroupError::Invalid("Commit references unknown proposal".into())
                        })?;
                    resolved.push(found);
                }
            }
        }

        let summaries: Vec<ProposalSummary> = resolved
            .iter()
            .map(|p| summarize_proposal(&p.proposal, &self.tree))
            .collect();
        if !is_external {
            if let Some(pol) = policy {
                let sender_id = self.member_identity_hex(sender_leaf);
                if !pol(sender_leaf, sender_id.as_deref(), &summaries) {
                    return Err(GroupError::PolicyRejected {
                        sender_leaf,
                        proposals: summaries,
                    });
                }
            }
        }

        let mut inline_adds = Vec::new();
        let mut ref_adds = Vec::new();
        let mut app_updates = Vec::new();
        let mut all_resolved_props = Vec::with_capacity(resolved.len());
        for (idx, pending) in resolved.iter().enumerate() {
            let is_inline = matches!(commit.proposals[idx], ProposalOrRef::Inline(_));
            match &pending.proposal {
                Proposal::Add { key_package } => {
                    if is_inline {
                        inline_adds.push(key_package.clone());
                    } else {
                        ref_adds.push(key_package.clone());
                    }
                }
                Proposal::AppDataUpdate { component_id, op } => {
                    app_updates.push((*component_id, op.clone()));
                }
                other => self.apply_proposal(other, pending.sender_leaf_index)?,
            }
            all_resolved_props.push(pending.proposal.clone());
        }
        self.apply_app_data_updates(&app_updates)?;
        let mut new_leaves_in_commit = HashSet::new();
        for kp in inline_adds.iter().chain(&ref_adds) {
            let idx = self.apply_proposal_add(kp)?;
            new_leaves_in_commit.insert(idx as usize);
        }
        self.enforce_required_capabilities()?;

        let old_epoch = self.group_context.epoch;
        let removed_self = (self.my_leaf_index as usize) >= self.tree.leaf_count
            || self.tree.get_leaf(self.my_leaf_index as usize).is_none();
        if removed_self {
            self.pending_proposals.clear();
            self.sent_keys.clear();
            return Ok(DecryptedMessage {
                sender_leaf_index: sender_leaf,
                content_type: ContentType::Commit,
                content: commit_bytes.to_vec(),
                epoch: old_epoch,
                authenticated_data: Vec::new(),
                former_epoch: false,
                commit_proposals: summaries,
                removed_self: true,
                new_epoch: old_epoch + 1,
            });
        }

        let mut commit_secret = vec![0u8; crypto::HASH_LEN];
        if let Some(up) = &commit.update_path {
            if !up.leaf_node.verify_signature(Some(&self.group_context.group_id), Some(sender_leaf))
            {
                return Err(GroupError::Invalid(
                    "Invalid LeafNode signature in UpdatePath".into(),
                ));
            }
            if self.enforce_lifetimes {
                if let Some(lt) = up.leaf_node.lifetime {
                    let now = now_unix_secs() as u64;
                    if now < lt.not_before || now > lt.not_after {
                        return Err(GroupError::Invalid("LeafNode lifetime invalid".into()));
                    }
                }
            }
            if is_external && (sender_leaf as usize) >= self.tree.leaf_count {
                self.tree.set_leaf(sender_leaf as usize, None);
            }
            let pre_update_siblings = self.capture_pre_update_sibling_hashes(sender_leaf as usize);
            self.tree.set_leaf(sender_leaf as usize, Some(up.leaf_node.clone()));
            self.tree
                .apply_update_path(sender_leaf as usize, &up.nodes)
                .map_err(GroupError::Invalid)?;

            if !verify_parent_hash(
                &self.tree,
                sender_leaf as usize,
                up,
                &pre_update_siblings,
            )? {
                return Err(GroupError::Invalid(
                    "Parent hash verification failed for UpdatePath".into(),
                ));
            }

            let (recv_parent_hashes, _) =
                compute_sender_parent_hashes(&self.tree, sender_leaf as usize, &pre_update_siblings)?;
            let (f_dp, f_cp) = self.tree.filtered_direct_path(sender_leaf as usize);
            for &node_idx in &f_dp {
                if let Some(TreeNode::Parent(mut pn)) = self.tree.get_node(node_idx).cloned() {
                    pn.parent_hash = recv_parent_hashes.get(&node_idx).cloned().unwrap_or_default();
                    self.tree.set_parent(node_idx, Some(pn));
                }
            }

            let unfiltered_dp = tree_math::direct_path(sender_leaf as usize, self.tree.leaf_count);
            let my_path = tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count);

            let mut path_ctx = self.group_context.clone();
            path_ctx.epoch += 1;
            path_ctx.tree_hash = self.tree.tree_hash().to_vec();
            let path_dec_ctx_bytes = path_ctx.to_tls_bytes();

            let common_unfiltered_idx = unfiltered_dp
                .iter()
                .position(|n| my_path.contains(n))
                .ok_or_else(|| GroupError::Invalid("no common ancestor with sender".into()))?;
            let common_node = unfiltered_dp[common_unfiltered_idx];
            let common_filtered_idx = f_dp
                .iter()
                .position(|&n| n == common_node)
                .ok_or_else(|| GroupError::Invalid("common ancestor not in filtered_dp".into()))?;

            let path_node = &up.nodes[common_filtered_idx];
            let copath_node = f_cp[common_filtered_idx];
            let resolution: Vec<usize> = self
                .tree
                .resolution(copath_node)
                .into_iter()
                .filter(|&rn| {
                    !(tree_math::is_leaf(rn)
                        && new_leaves_in_commit.contains(&tree_math::node_to_leaf(rn)))
                })
                .collect();

            let my_node = tree_math::leaf_to_node(self.my_leaf_index as usize);
            let mut recovered_ps: Option<Vec<u8>> = None;
            for (i, &rn) in resolution.iter().enumerate() {
                if i >= path_node.encrypted_path_secret.len() {
                    continue;
                }
                let key_opt = if rn == my_node {
                    Some(&self.encryption_private_key)
                } else {
                    self.path_private_keys.get(&rn)
                };
                if let Some(key) = key_opt {
                    let ct = &path_node.encrypted_path_secret[i];
                    if let Ok(ps) = crypto::decrypt_with_label(
                        key,
                        "UpdatePathNode",
                        &path_dec_ctx_bytes,
                        &ct.kem_output,
                        &ct.ciphertext,
                    ) {
                        recovered_ps = Some(ps);
                        break;
                    }
                }
            }
            let recovered_ps = recovered_ps.ok_or_else(|| {
                GroupError::Undecryptable("could not decrypt any UpdatePathNode path_secret".into())
            })?;

            self.remember_path_keys(common_node, &recovered_ps)?;
            let steps_to_root = unfiltered_dp.len() - common_unfiltered_idx - 1;
            let mut cur_ps = recovered_ps;
            for _ in 0..steps_to_root {
                cur_ps = crypto::derive_secret(&cur_ps, "path")?;
            }
            commit_secret = crypto::derive_secret(&cur_ps, "path")?;
        }

        let conf_hash_input = build_confirmed_transcript_hash_input(
            &commit,
            sender_leaf,
            &self.group_context.group_id,
            old_epoch,
            signature,
            wire_format,
        );
        let mut conf_w = TlsWriter::default();
        conf_w.put_bytes(&self.interim_transcript_hash);
        conf_w.put_bytes(&conf_hash_input);
        let new_confirmed = crypto::sha256(conf_w.as_slice()).to_vec();

        self.group_context.epoch = old_epoch + 1;
        self.group_context.tree_hash = self.tree.tree_hash().to_vec();
        self.group_context.confirmed_transcript_hash = new_confirmed.clone();

        let psk_secret = [0u8; crypto::HASH_LEN];
        let eff_init = if let Some(Proposal::ExternalInit { kem_output }) = all_resolved_props
            .iter()
            .find(|p| matches!(p, Proposal::ExternalInit { .. }))
        {
            let ctx = schedule::mls_exporter(&self.epoch_secrets.exporter_secret, "", &[], 0).ok();
            let _ = ctx; // ExternalInit uses setup_base_r_export over external_secret
            let ekp = crypto::hpke_derive_key_pair(&self.epoch_secrets.external_secret)?;
            crypto::hpke_setup_base_r_export(
                kem_output,
                &ekp.private_key,
                &[],
                b"MLS 1.0 external init secret",
                crypto::HASH_LEN,
            )?
        } else {
            self.init_secret.clone()
        };

        self.epoch_secrets = schedule::derive_epoch_secrets(
            &self.group_context.to_tls_bytes(),
            &commit_secret,
            &eff_init,
            &psk_secret,
        )?;
        self.init_secret = self.epoch_secrets.init_secret.clone();
        self.secret_tree =
            SecretTree::new(&self.epoch_secrets.encryption_secret, self.tree.leaf_count);
        self.push_retained_epoch(retained_for_this_epoch);

        let expected_tag = compute_confirmation_tag(&self.epoch_secrets.confirmation_key, &new_confirmed);
        if confirmation_tag.is_empty() || !crypto::constant_time_eq(confirmation_tag, &expected_tag)
        {
            return Err(GroupError::Invalid(
                "Confirmation tag verification failed".into(),
            ));
        }

        let mut interim_w = TlsWriter::default();
        interim_w.put_bytes(&new_confirmed);
        interim_w.put_opaque_varint(&expected_tag);
        self.interim_transcript_hash = crypto::sha256(interim_w.as_slice()).to_vec();

        self.pending_proposals.clear();
        self.sent_keys.clear();

        Ok(DecryptedMessage {
            sender_leaf_index: sender_leaf,
            content_type: ContentType::Commit,
            content: commit_bytes.to_vec(),
            epoch: old_epoch,
            authenticated_data: Vec::new(),
            former_epoch: false,
            commit_proposals: summaries,
            removed_self: false,
            new_epoch: self.group_context.epoch,
        })
    }

    fn apply_proposal(&mut self, p: &Proposal, sender_leaf: u32) -> Result<(), GroupError> {
        match p {
            Proposal::Remove { removed_leaf_index } => {
                if *removed_leaf_index == sender_leaf {
                    return Err(GroupError::Invalid("Remove cannot target self".into()));
                }
                if (*removed_leaf_index as usize) >= self.tree.leaf_count
                    || self.tree.get_leaf(*removed_leaf_index as usize).is_none()
                {
                    return Err(GroupError::Invalid("Remove target invalid".into()));
                }
                self.tree.remove_leaf(*removed_leaf_index as usize);
            }
            Proposal::SelfRemove => {
                if (sender_leaf as usize) >= self.tree.leaf_count
                    || self.tree.get_leaf(sender_leaf as usize).is_none()
                {
                    return Err(GroupError::Invalid("SelfRemove leaf blank".into()));
                }
                self.tree.remove_leaf(sender_leaf as usize);
            }
            Proposal::Update { leaf_node } => {
                if !leaf_node.verify_signature(Some(&self.group_context.group_id), Some(sender_leaf))
                {
                    return Err(GroupError::Invalid("Invalid Update LeafNode signature".into()));
                }
                self.tree
                    .update_leaf(sender_leaf as usize, leaf_node.clone());
            }
            Proposal::GroupContextExtensions { extensions } => {
                for ext in extensions {
                    let ok = DEFAULT_RFC_EXTENSION_TYPES.contains(&ext.extension_type)
                        || self.known_extension_types.contains(&ext.extension_type)
                        || (0..self.tree.leaf_count).all(|i| {
                            self.tree
                                .get_leaf(i)
                                .is_none_or(|l| l.capabilities.extensions.contains(&ext.extension_type))
                        });
                    if !ok {
                        return Err(GroupError::Invalid(format!(
                            "Unsupported extension type 0x{:04x}",
                            ext.extension_type
                        )));
                    }
                }
                self.group_context.extensions = extensions.clone();
            }
            Proposal::ExternalInit { .. } | Proposal::Psk(_) | Proposal::ReInit { .. } => {}
            Proposal::Add { .. } | Proposal::AppDataUpdate { .. } => unreachable!(),
        }
        Ok(())
    }

    fn apply_app_data_updates(&mut self, updates: &[(u16, AppDataOp)]) -> Result<(), GroupError> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut dict = crate::mls::extensions::AppDataDictionary::from_extensions(
            &self.group_context.extensions,
        )?
        .unwrap_or_default();
        for (cid, op) in updates {
            dict = match op {
                AppDataOp::Update(data) => dict.with(*cid, data.clone()),
                AppDataOp::Remove => dict.without(*cid),
            };
        }
        let dict_ext = dict.to_extension();
        self.group_context.extensions.retain(|e| {
            e.extension_type != crate::mls::extensions::APP_DATA_DICTIONARY_EXTENSION_TYPE
        });
        self.group_context.extensions.push(dict_ext);
        Ok(())
    }

    fn apply_proposal_add(&mut self, kp: &MlsKeyPackage) -> Result<u32, GroupError> {
        if !kp.verify_signature() {
            return Err(GroupError::Invalid("Invalid Add KeyPackage signature".into()));
        }
        let ln = &kp.leaf_node;
        if self.enforce_lifetimes {
            if let Some(lt) = ln.lifetime {
                let now = now_unix_secs() as u64;
                if now < lt.not_before || now > lt.not_after {
                    return Err(GroupError::Invalid("Add KeyPackage lifetime expired".into()));
                }
            }
        }
        if !ln.capabilities.versions.contains(&1) || !ln.capabilities.ciphersuites.contains(&1) {
            return Err(GroupError::Invalid("Add KeyPackage missing v1/0x0001".into()));
        }
        if let Some(req) = RequiredCapabilities::from_extensions(&self.group_context.extensions) {
            ln.capabilities
                .meets_requirements(&req)
                .map_err(GroupError::Invalid)?;
        }
        let idx = self
            .tree
            .add_leaf(ln.clone())
            .map_err(GroupError::Invalid)?;
        Ok(idx as u32)
    }

    fn enforce_required_capabilities(&self) -> Result<(), GroupError> {
        let Some(req) = RequiredCapabilities::from_extensions(&self.group_context.extensions) else {
            return Ok(());
        };
        for i in 0..self.tree.leaf_count {
            if let Some(l) = self.tree.get_leaf(i) {
                l.capabilities
                    .meets_requirements(&req)
                    .map_err(GroupError::Invalid)?;
            }
        }
        Ok(())
    }

    fn capture_pre_update_sibling_hashes(&self, sender_leaf: usize) -> BTreeMap<usize, [u8; 32]> {
        let dp = tree_math::direct_path(sender_leaf, self.tree.leaf_count);
        let total = tree_math::node_count(self.tree.leaf_count);
        let mut map = BTreeMap::new();
        for (i, _) in dp.iter().enumerate() {
            let child = if i == 0 {
                tree_math::leaf_to_node(sender_leaf)
            } else {
                dp[i - 1]
            };
            if let Some(sib) = tree_math::sibling(child, total) {
                map.insert(i, self.tree.tree_hash_node(sib));
            }
        }
        map
    }
}

pub fn external_pub_key(external_secret: &[u8]) -> Result<Extension, GroupError> {
    let kp = crypto::hpke_derive_key_pair(external_secret)?;
    let mut w = TlsWriter::default();
    w.put_opaque_varint(&kp.public_key);
    Ok(Extension {
        extension_type: EXTERNAL_PUB_EXTENSION_TYPE,
        extension_data: w.into_bytes(),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_leaf_node(
    encryption_key: Vec<u8>,
    signature_key: Vec<u8>,
    identity: Vec<u8>,
    source: LeafNodeSource,
    signing_key: &[u8],
    group_id: Option<&[u8]>,
    leaf_index: Option<u32>,
    parent_hash: Option<Vec<u8>>,
    capabilities: Capabilities,
    extensions: Vec<Extension>,
    lifetime: Option<Lifetime>,
) -> Result<LeafNode, GroupError> {
    let resolved_lifetime = if source == LeafNodeSource::KeyPackage {
        Some(lifetime.unwrap_or_else(|| {
            let nb = (now_unix_secs() as u64).saturating_sub(LIFETIME_SKEW_SECS);
            Lifetime {
                not_before: nb,
                not_after: nb + LIFETIME_SPAN_SECS,
            }
        }))
    } else {
        None
    };
    let mut ln = LeafNode {
        encryption_key,
        signature_key,
        credential: Credential::Basic(identity),
        capabilities,
        leaf_node_source: source,
        lifetime: resolved_lifetime,
        parent_hash,
        extensions,
        signature: Vec::new(),
    };
    let tbs = ln.encode_tbs(group_id, leaf_index);
    ln.signature = crypto::sign_with_label(signing_key, "LeafNodeTBS", &tbs)?;
    Ok(ln)
}

fn open_private_message(
    pm: &PrivateMessage,
    sender_data_secret: &[u8],
    tree: &RatchetTree,
    secret_tree: &mut SecretTree,
    mut own_sent: Option<(u32, &mut BTreeMap<u32, KeyNonceGeneration>)>,
) -> Result<(u32, Vec<u8>), GroupError> {
    let sample = &pm.ciphertext[..pm.ciphertext.len().min(crypto::HASH_LEN)];
    let sd_key = crypto::expand_with_label(sender_data_secret, "key", sample, crypto::AEAD_KEY_LEN)?;
    let sd_nonce =
        crypto::expand_with_label(sender_data_secret, "nonce", sample, crypto::AEAD_NONCE_LEN)?;
    let sd_aad = build_sender_data_aad(&pm.group_id, pm.epoch, pm.content_type);
    let sd_plain = crypto::aead_decrypt(&sd_key, &sd_nonce, &sd_aad, &pm.encrypted_sender_data)
        .map_err(|_| GroupError::Undecryptable("sender_data AEAD decrypt failed".into()))?;
    let mut sr = TlsReader::new(&sd_plain);
    let sender_leaf = sr.read_u32()?;
    let generation = sr.read_u32()?;
    let reuse_guard = sr.read_bytes(REUSE_GUARD_LEN)?;

    if (sender_leaf as usize) >= tree.leaf_count || tree.get_leaf(sender_leaf as usize).is_none() {
        return Err(GroupError::Invalid(format!(
            "sender leaf {sender_leaf} out of range or blank"
        )));
    }

    let kng = if let Some((own_leaf, sent)) = own_sent.as_mut() {
        if *own_leaf == sender_leaf {
            if let Some(k) = sent.remove(&generation) {
                k
            } else {
                match pm.content_type {
                    ContentType::Application => {
                        secret_tree.application_key_nonce_for_generation(sender_leaf, generation)?
                    }
                    ContentType::Commit | ContentType::Proposal => {
                        secret_tree.handshake_key_nonce_for_generation(sender_leaf, generation)?
                    }
                }
            }
        } else {
            match pm.content_type {
                ContentType::Application => {
                    secret_tree.application_key_nonce_for_generation(sender_leaf, generation)?
                }
                ContentType::Commit | ContentType::Proposal => {
                    secret_tree.handshake_key_nonce_for_generation(sender_leaf, generation)?
                }
            }
        }
    } else {
        match pm.content_type {
            ContentType::Application => {
                secret_tree.application_key_nonce_for_generation(sender_leaf, generation)?
            }
            ContentType::Commit | ContentType::Proposal => {
                secret_tree.handshake_key_nonce_for_generation(sender_leaf, generation)?
            }
        }
    };

    let mut guarded_nonce = kng.nonce;
    for i in 0..REUSE_GUARD_LEN {
        guarded_nonce[i] ^= reuse_guard[i];
    }
    let content_aad = build_private_content_aad(&pm.group_id, pm.epoch, pm.content_type, &pm.authenticated_data);
    let plaintext = crypto::aead_decrypt(&kng.key, &guarded_nonce, &content_aad, &pm.ciphertext)
        .map_err(|_| GroupError::Undecryptable("content AEAD decrypt failed".into()))?;
    Ok((sender_leaf, plaintext))
}

pub fn compute_confirmation_tag(confirmation_key: &[u8], confirmed_transcript_hash: &[u8]) -> Vec<u8> {
    crypto::hmac_sha256(confirmation_key, confirmed_transcript_hash).to_vec()
}

fn build_private_content_aad(
    group_id: &[u8],
    epoch: u64,
    content_type: ContentType,
    aad: &[u8],
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    w.put_u8(content_type as u8);
    w.put_opaque_varint(aad);
    w.into_bytes()
}

fn build_sender_data_aad(group_id: &[u8], epoch: u64, content_type: ContentType) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    w.put_u8(content_type as u8);
    w.into_bytes()
}

fn build_app_framed_content_tbs(
    group_id: &[u8],
    epoch: u64,
    sender_leaf: u32,
    aad: &[u8],
    app_data: &[u8],
    ctx: &GroupContext,
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(MLS_VERSION_10);
    w.put_u16(WireFormat::PrivateMessage as u16);
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    encode_sender_into(
        &mut w,
        Sender {
            sender_type: SenderType::Member,
            leaf_index: sender_leaf,
        },
    );
    w.put_opaque_varint(aad);
    w.put_u8(ContentType::Application as u8);
    w.put_opaque_varint(app_data);
    ctx.encode_tls(&mut w);
    w.into_bytes()
}

fn build_proposal_framed_content_tbs(
    group_id: &[u8],
    epoch: u64,
    sender: Sender,
    aad: &[u8],
    proposal_bytes: &[u8],
    ctx: &GroupContext,
    wire_format: WireFormat,
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(MLS_VERSION_10);
    w.put_u16(wire_format as u16);
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    encode_sender_into(&mut w, sender);
    w.put_opaque_varint(aad);
    w.put_u8(ContentType::Proposal as u8);
    w.put_bytes(proposal_bytes);
    if sender.sender_type == SenderType::Member {
        ctx.encode_tls(&mut w);
    }
    w.into_bytes()
}

fn build_authenticated_proposal_content(
    wire_format: WireFormat,
    group_id: &[u8],
    epoch: u64,
    sender: Sender,
    aad: &[u8],
    proposal_bytes: &[u8],
    signature: &[u8],
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(wire_format as u16);
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    encode_sender_into(&mut w, sender);
    w.put_opaque_varint(aad);
    w.put_u8(ContentType::Proposal as u8);
    w.put_bytes(proposal_bytes);
    w.put_opaque_varint(signature);
    w.into_bytes()
}

fn build_commit_framed_content_tbs(
    group_id: &[u8],
    epoch: u64,
    sender_leaf: u32,
    commit_bytes: &[u8],
    group_context_bytes: &[u8],
    wire_format: WireFormat,
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(MLS_VERSION_10);
    w.put_u16(wire_format as u16);
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    encode_sender_into(
        &mut w,
        Sender {
            sender_type: SenderType::Member,
            leaf_index: sender_leaf,
        },
    );
    w.put_opaque_varint(&[]);
    w.put_u8(ContentType::Commit as u8);
    w.put_bytes(commit_bytes);
    w.put_bytes(group_context_bytes);
    w.into_bytes()
}

#[allow(clippy::too_many_arguments)]
fn frame_public_message_commit(
    group_id: &[u8],
    epoch: u64,
    sender_leaf: u32,
    commit_bytes: &[u8],
    confirmation_tag: &[u8],
    signature: &[u8],
    membership_key: &[u8],
    tbs_bytes: &[u8],
) -> Vec<u8> {
    let mut tbm = TlsWriter::default();
    tbm.put_bytes(tbs_bytes);
    tbm.put_opaque_varint(signature);
    tbm.put_opaque_varint(confirmation_tag);
    let mtag = crypto::hmac_sha256(membership_key, tbm.as_slice());

    let pm = PublicMessage {
        group_id: group_id.to_vec(),
        epoch,
        sender: Sender {
            sender_type: SenderType::Member,
            leaf_index: sender_leaf,
        },
        authenticated_data: Vec::new(),
        content_type: ContentType::Commit,
        content: commit_bytes.to_vec(),
        signature: signature.to_vec(),
        confirmation_tag: Some(confirmation_tag.to_vec()),
        membership_tag: Some(mtag.to_vec()),
    };
    MlsMessage::from_public_message(&pm).to_tls_bytes()
}

pub fn build_confirmed_transcript_hash_input(
    commit: &Commit,
    sender_leaf: u32,
    group_id: &[u8],
    epoch: u64,
    signature: &[u8],
    wire_format: WireFormat,
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(wire_format as u16);
    w.put_opaque_varint(group_id);
    w.put_u64(epoch);
    w.put_u8(SenderType::Member as u8);
    w.put_u32(sender_leaf);
    w.put_opaque_varint(&[]);
    w.put_u8(ContentType::Commit as u8);
    commit.encode_tls(&mut w);
    w.put_opaque_varint(signature);
    w.into_bytes()
}

fn encode_parent_hash_input(
    encryption_key: &[u8],
    parent_hash: &[u8],
    original_sibling_tree_hash: &[u8],
) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_opaque_varint(encryption_key);
    w.put_opaque_varint(parent_hash);
    w.put_opaque_varint(original_sibling_tree_hash);
    w.into_bytes()
}

fn compute_sender_parent_hashes(
    tree: &RatchetTree,
    sender_leaf: usize,
    pre_update_siblings: &BTreeMap<usize, [u8; 32]>,
) -> Result<(BTreeMap<usize, Vec<u8>>, Vec<u8>), GroupError> {
    let (f_dp, _) = tree.filtered_direct_path(sender_leaf);
    let unfiltered_dp = tree_math::direct_path(sender_leaf, tree.leaf_count);
    if f_dp.is_empty() {
        return Ok((BTreeMap::new(), Vec::new()));
    }
    let filtered_levels: Vec<usize> = f_dp
        .iter()
        .map(|d| unfiltered_dp.iter().position(|u| u == d).unwrap())
        .collect();
    let mut hashes: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    hashes.insert(*f_dp.last().unwrap(), Vec::new());

    if f_dp.len() >= 2 {
        for i in (0..f_dp.len() - 1).rev() {
            let x_idx = f_dp[i];
            let p_idx = f_dp[i + 1];
            let p_level = filtered_levels[i + 1];
            let Some(TreeNode::Parent(pn)) = tree.get_node(p_idx) else {
                hashes.insert(x_idx, Vec::new());
                continue;
            };
            let sib_hash = pre_update_siblings
                .get(&p_level)
                .ok_or_else(|| GroupError::Invalid("missing pre-update sibling hash".into()))?;
            let ph_in = encode_parent_hash_input(
                &pn.encryption_key,
                hashes.get(&p_idx).map(Vec::as_slice).unwrap_or(&[]),
                sib_hash,
            );
            hashes.insert(x_idx, crypto::sha256(&ph_in).to_vec());
        }
    }

    let imm_idx = f_dp[0];
    let imm_level = filtered_levels[0];
    let leaf_ph = if let Some(TreeNode::Parent(pn)) = tree.get_node(imm_idx) {
        let sib_hash = pre_update_siblings
            .get(&imm_level)
            .ok_or_else(|| GroupError::Invalid("missing immediate sibling hash".into()))?;
        let ph_in = encode_parent_hash_input(
            &pn.encryption_key,
            hashes.get(&imm_idx).map(Vec::as_slice).unwrap_or(&[]),
            sib_hash,
        );
        crypto::sha256(&ph_in).to_vec()
    } else {
        Vec::new()
    };

    Ok((hashes, leaf_ph))
}

fn verify_parent_hash(
    tree: &RatchetTree,
    sender_leaf: usize,
    up: &UpdatePath,
    pre_update_siblings: &BTreeMap<usize, [u8; 32]>,
) -> Result<bool, GroupError> {
    let (f_dp, _) = tree.filtered_direct_path(sender_leaf);
    if f_dp.is_empty() {
        return Ok(true);
    }
    let (_, expected_leaf_ph) =
        compute_sender_parent_hashes(tree, sender_leaf, pre_update_siblings)?;
    let actual = up.leaf_node.parent_hash.as_deref().unwrap_or(&[]);
    Ok(actual == expected_leaf_ph.as_slice())
}

fn verify_tree_parent_hashes_for_join(tree: &RatchetTree) -> Option<String> {
    if tree.leaf_count == 0 {
        return None;
    }
    for p_idx in tree.parent_node_indices() {
        let Some(TreeNode::Parent(pn)) = tree.get_node(p_idx) else {
            continue;
        };
        let excluded: HashSet<u32> = pn.unmerged_leaves.iter().copied().collect();
        let left_idx = tree_math::left(p_idx);
        let right_idx = tree_math::right(p_idx);

        let hash_with_sib = |sib: usize| {
            let orig_sib = tree.original_tree_hash_node(sib, &excluded);
            crypto::sha256(&encode_parent_hash_input(
                &pn.encryption_key,
                &pn.parent_hash,
                &orig_sib,
            ))
        };
        let exp_left = hash_with_sib(right_idx);
        let exp_right = hash_with_sib(left_idx);
        let found_left = tree
            .resolution_excluding(left_idx, &excluded)
            .into_iter()
            .any(|rn| tree.parent_hash_of(rn) == Some(exp_left.as_slice()));
        let found_right = tree
            .resolution_excluding(right_idx, &excluded)
            .into_iter()
            .any(|rn| tree.parent_hash_of(rn) == Some(exp_right.as_slice()));
        if found_left == found_right {
            return Some(format!(
                "parent node {p_idx} invalid (matched left={found_left} right={found_right})"
            ));
        }
    }
    None
}

fn summarize_proposal(p: &Proposal, tree: &RatchetTree) -> ProposalSummary {
    match p {
        Proposal::Add { key_package } => ProposalSummary::Add {
            identity_hex: key_package
                .leaf_node
                .credential
                .identity_hex()
                .unwrap_or_default(),
            kp_ref_hex: hex::encode(key_package.reference()),
        },
        Proposal::Remove { removed_leaf_index } => ProposalSummary::Remove {
            leaf_index: *removed_leaf_index,
            identity_hex: tree
                .get_leaf(*removed_leaf_index as usize)
                .and_then(|l| l.credential.identity_hex()),
        },
        Proposal::Update { .. } => ProposalSummary::Update,
        Proposal::GroupContextExtensions { extensions } => {
            let new_metadata = extensions
                .iter()
                .find(|e| e.extension_type == crate::mls::extensions::GROUP_METADATA_EXTENSION_TYPE)
                .and_then(|e| crate::mls::extensions::GroupMetadata::decode(&e.extension_data).ok());
            ProposalSummary::GroupContextExtensions { new_metadata }
        }
        other => ProposalSummary::Other(format!("{:?}", other.proposal_type())),
    }
}
