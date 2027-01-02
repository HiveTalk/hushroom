//! Core MLS 1.0 (0x0001) group engine: creation, Welcome join, commits, proposals,
//! PrivateMessage / PublicMessage encrypt & decrypt, former-epoch retention, and rollback safety.

use crate::mls::crypto::{self, CIPHERSUITE_ID};
use crate::mls::extensions::{
    DEFAULT_RFC_EXTENSION_TYPES, EXTERNAL_PUB_EXTENSION_TYPE, Extension,
    RATCHET_TREE_EXTENSION_TYPE, RequiredCapabilities,
};
use crate::mls::framing::{
    ContentType, MLS_VERSION_10, MlsMessage, PrivateMessage, PublicMessage, Sender, SenderType,
    WireFormat, encode_sender_into,
};
use crate::mls::messages::{
    AppDataOp, Commit, EncryptedGroupSecrets, GroupInfo, GroupSecrets, KeyPackageBundle,
    MlsKeyPackage, Proposal, ProposalOrRef, ProposalSummary, Welcome,
};
use crate::mls::schedule::{
    self, EpochSecrets, GroupContext, KeyNonceGeneration, SecretTree, SenderRatchetState,
};
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use crate::mls::tree::{Capabilities, Credential, LeafNode, LeafNodeSource, Lifetime, RatchetTree};
use crate::mls::tree_math;
use crate::mls::treekem::{self, PathSecrets, PathStep};
use crate::mls::wipe;
use crate::nostr::relay::now_unix_secs;
use std::collections::{BTreeMap, HashMap, HashSet};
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

crate::mls::wipe::wipe_on_drop!(RetainedEpochReceiverData {
    sender_data_secret,
    encryption_secret,
    exporter_secret,
    resumption_psk,
    skipped_application_secrets,
    node_secrets,
});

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

crate::mls::wipe::wipe_on_drop!(MlsGroupState {
    init_secret,
    signing_private_key,
    encryption_private_key,
    encryption_secret,
    path_private_keys,
    node_secrets,
    skipped_application_secrets,
    skipped_handshake_secrets,
});

#[derive(Clone, Debug)]
pub struct CommitResult {
    pub commit_bytes: Vec<u8>,
    pub welcome_bytes: Option<Vec<u8>>,
    pub group_info_bytes: Option<Vec<u8>>,
    pub framed_commit_bytes: Vec<u8>,
    pub pre_commit_exporter_secret: Vec<u8>,
    pub new_epoch: u64,
}

crate::mls::wipe::wipe_on_drop!(CommitResult {
    pre_commit_exporter_secret
});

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

crate::mls::wipe::wipe_on_drop!(MlsGroup {
    init_secret,
    signing_private_key,
    encryption_private_key,
    path_private_keys,
});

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

    /// Checks whether the leaf at `leaf_index` carries a valid account identity proof (`0x8009`).
    pub fn is_leaf_confirmed(&self, leaf_index: u32) -> bool {
        self.tree
            .get_leaf(leaf_index as usize)
            .is_some_and(crate::mls::extensions::verify_leaf_account_identity_proof)
    }

    /// Returns true if the account has at least one leaf in the current ratchet tree
    /// and EVERY current tree leaf for that account is confirmed with a valid `0x8009` proof.
    pub fn is_account_confirmed(&self, account_hex: &str) -> bool {
        let target = account_hex.trim().to_ascii_lowercase();
        let mut found = false;
        for i in 0..self.tree.leaf_count {
            if let Some(leaf) = self.tree.get_leaf(i)
                && let Some(leaf_acc) = leaf.credential.identity_hex()
                && leaf_acc == target
            {
                found = true;
                if !crate::mls::extensions::verify_leaf_account_identity_proof(leaf) {
                    return false;
                }
            }
        }
        found
    }

    /// Returns the set of all confirmed account hex strings in the current ratchet tree.
    pub fn confirmed_accounts(&self) -> HashSet<String> {
        let mut by_account: HashMap<String, Vec<&LeafNode>> = HashMap::new();
        for i in 0..self.tree.leaf_count {
            if let Some(leaf) = self.tree.get_leaf(i)
                && let Some(leaf_acc) = leaf.credential.identity_hex()
            {
                by_account.entry(leaf_acc).or_default().push(leaf);
            }
        }
        let mut confirmed = HashSet::new();
        for (acc, leaves) in by_account {
            if !leaves.is_empty()
                && leaves
                    .iter()
                    .all(|l| crate::mls::extensions::verify_leaf_account_identity_proof(l))
            {
                confirmed.insert(acc);
            }
        }
        confirmed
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
        Self::create_with_proof(
            identity,
            group_id,
            initial_extensions,
            capabilities,
            known_extension_types,
            None,
        )
    }

    pub fn create_with_proof(
        identity: Vec<u8>,
        group_id: Vec<u8>,
        initial_extensions: Vec<Extension>,
        capabilities: Capabilities,
        known_extension_types: HashSet<u16>,
        nostr_keys: Option<&crate::nostr::keys::NostrKeys>,
    ) -> Result<Self, GroupError> {
        let mut sig_kp = crypto::ed25519_generate();
        let mut enc_kp = crypto::x25519_generate();
        let leaf_extensions = if let Some(keys) = nostr_keys {
            let sig_pub32: &[u8; 32] = sig_kp
                .public_key
                .as_slice()
                .try_into()
                .map_err(|_| GroupError::Invalid("invalid ed25519 public key length".into()))?;
            let proof = crate::mls::extensions::create_account_identity_proof(
                keys,
                sig_pub32,
                now_unix_secs() as u64,
            )
            .map_err(GroupError::Invalid)?;
            crate::mls::extensions::build_leaf_app_data_dictionary_with_proof(&[], &proof)
        } else {
            Vec::new()
        };
        let leaf_node = build_leaf_node(
            std::mem::take(&mut enc_kp.public_key),
            std::mem::take(&mut sig_kp.public_key),
            identity,
            LeafNodeSource::KeyPackage,
            &sig_kp.private_key,
            None,
            None,
            None,
            capabilities,
            leaf_extensions,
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
        let epoch_secrets =
            schedule::derive_epoch_secrets(&group_context.to_tls_bytes(), &zero, &zero, &zero)?;
        let secret_tree = SecretTree::new(&epoch_secrets.encryption_secret, 1);
        let init_secret = epoch_secrets.init_secret.clone();

        Ok(Self {
            group_context,
            tree,
            my_leaf_index: 0,
            epoch_secrets,
            secret_tree,
            init_secret,
            signing_private_key: std::mem::take(&mut sig_kp.private_key),
            encryption_private_key: std::mem::take(&mut enc_kp.private_key),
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
        Self::generate_key_package_with_proof(
            identity,
            capabilities,
            key_package_extensions,
            lifetime,
            None,
        )
    }

    pub fn generate_key_package_with_proof(
        identity: Vec<u8>,
        capabilities: Capabilities,
        key_package_extensions: Vec<Extension>,
        lifetime: Option<Lifetime>,
        nostr_keys: Option<&crate::nostr::keys::NostrKeys>,
    ) -> Result<KeyPackageBundle, GroupError> {
        let mut init_kp = crypto::x25519_generate();
        let mut enc_kp = crypto::x25519_generate();
        let mut sig_kp = crypto::ed25519_generate();

        let leaf_extensions = if let Some(keys) = nostr_keys {
            let sig_pub32: &[u8; 32] = sig_kp
                .public_key
                .as_slice()
                .try_into()
                .map_err(|_| GroupError::Invalid("invalid ed25519 public key length".into()))?;
            let proof = crate::mls::extensions::create_account_identity_proof(
                keys,
                sig_pub32,
                now_unix_secs() as u64,
            )
            .map_err(GroupError::Invalid)?;
            crate::mls::extensions::build_leaf_app_data_dictionary_with_proof(&[], &proof)
        } else {
            Vec::new()
        };

        let leaf_node = build_leaf_node(
            std::mem::take(&mut enc_kp.public_key),
            std::mem::take(&mut sig_kp.public_key),
            identity,
            LeafNodeSource::KeyPackage,
            &sig_kp.private_key,
            None,
            None,
            None,
            capabilities,
            leaf_extensions,
            lifetime,
        )?;
        let mut kp = MlsKeyPackage {
            version: MLS_VERSION_10,
            cipher_suite: CIPHERSUITE_ID,
            init_key: std::mem::take(&mut init_kp.public_key),
            leaf_node,
            extensions: key_package_extensions,
            signature: Vec::new(),
        };
        kp.signature =
            crypto::sign_with_label(&sig_kp.private_key, "KeyPackageTBS", &kp.encode_tbs())?;
        Ok(KeyPackageBundle {
            key_package: kp,
            init_private_key: std::mem::take(&mut init_kp.private_key),
            encryption_private_key: std::mem::take(&mut enc_kp.private_key),
            signature_private_key: std::mem::take(&mut sig_kp.private_key),
        })
    }

    pub fn process_welcome(
        welcome_bytes: &[u8],
        bundle: &KeyPackageBundle,
        external_ratchet_tree: Option<&RatchetTree>,
        known_extension_types: HashSet<u16>,
    ) -> Result<Self, GroupError> {
        Self::process_welcome_from(
            welcome_bytes,
            bundle,
            external_ratchet_tree,
            known_extension_types,
        )
        .map(|(joined, _)| joined)
    }

    /// As [`Self::process_welcome`], and also the leaf of the member who
    /// made the welcome: the one whose signature its group information
    /// carries, checked here against that leaf's key.
    pub fn process_welcome_from(
        welcome_bytes: &[u8],
        bundle: &KeyPackageBundle,
        external_ratchet_tree: Option<&RatchetTree>,
        known_extension_types: HashSet<u16>,
    ) -> Result<(Self, u32), GroupError> {
        let mut r = TlsReader::new(welcome_bytes);
        let msg = MlsMessage::decode_tls(&mut r)?;
        if msg.wire_format != WireFormat::Welcome {
            return Err(GroupError::Invalid("expected Welcome wire format".into()));
        }
        let welcome = decode_whole(&msg.payload, Welcome::decode_tls)?;
        if welcome.cipher_suite != bundle.key_package.cipher_suite {
            return Err(GroupError::Invalid("Welcome ciphersuite mismatch".into()));
        }

        let my_ref = bundle.key_package.reference();
        let my_secrets = welcome
            .secrets
            .iter()
            .find(|s| s.new_member == my_ref.as_slice())
            .ok_or_else(|| {
                GroupError::Invalid("Welcome has no secrets for our KeyPackage".into())
            })?;

        let gs_bytes = zeroize::Zeroizing::new(crypto::decrypt_with_label(
            &bundle.init_private_key,
            "Welcome",
            &welcome.encrypted_group_info,
            &my_secrets.encrypted_group_secrets.kem_output,
            &my_secrets.encrypted_group_secrets.ciphertext,
        )?);
        let mut gsr = TlsReader::new(&gs_bytes);
        let mut group_secrets = GroupSecrets::decode_tls(&mut gsr)?;

        let psk_secret = [0u8; crypto::HASH_LEN];
        let member_secret = zeroize::Zeroizing::new(crypto::hkdf_extract(
            &group_secrets.joiner_secret,
            &psk_secret,
        ));
        let welcome_secret = crypto::derive_secret(&member_secret, "welcome")?;
        let welcome_key = zeroize::Zeroizing::new(crypto::expand_with_label(
            &welcome_secret,
            "key",
            &[],
            crypto::AEAD_KEY_LEN,
        )?);
        let welcome_nonce = zeroize::Zeroizing::new(crypto::expand_with_label(
            &welcome_secret,
            "nonce",
            &[],
            crypto::AEAD_NONCE_LEN,
        )?);

        let group_info_bytes = crypto::aead_decrypt(
            &welcome_key,
            &welcome_nonce,
            &[],
            &welcome.encrypted_group_info,
        )?;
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
            return Err(GroupError::Invalid(
                "Welcome GroupInfo missing ratchet_tree".into(),
            ));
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

        if let Some(reason) = treekem::parent_hash_fault(&tree) {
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
            std::mem::take(&mut group_secrets.joiner_secret),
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

        if let Some(path_secret) = group_secrets
            .path_secret
            .take()
            .map(zeroize::Zeroizing::new)
        {
            let steps = treekem::joiner_secrets(
                &joined.tree,
                group_info.signer as usize,
                my_leaf_index as usize,
                &path_secret,
            )?;
            joined.keep_path_keys(group_info.signer as usize, &steps);
        }
        Ok((joined, group_info.signer))
    }

    pub fn restore(
        mut state: MlsGroupState,
        known_extension_types: HashSet<u16>,
    ) -> Result<Self, GroupError> {
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&state.tree_bytes))?;
        let mut secret_tree = SecretTree::new(&state.encryption_secret, tree.leaf_count);
        secret_tree.import_state(
            std::mem::take(&mut state.node_secrets),
            std::mem::take(&mut state.sender_ratchet_states),
            std::mem::take(&mut state.skipped_application_secrets),
            std::mem::take(&mut state.skipped_handshake_secrets),
        );
        Ok(Self {
            group_context: state.group_context.clone(),
            tree,
            my_leaf_index: state.my_leaf_index,
            epoch_secrets: state.epoch_secrets.clone(),
            secret_tree,
            init_secret: std::mem::take(&mut state.init_secret),
            signing_private_key: std::mem::take(&mut state.signing_private_key),
            encryption_private_key: std::mem::take(&mut state.encryption_private_key),
            interim_transcript_hash: std::mem::take(&mut state.interim_transcript_hash),
            path_private_keys: std::mem::take(&mut state.path_private_keys),
            pending_proposals: std::mem::take(&mut state.pending_proposals),
            sent_keys: BTreeMap::new(),
            retained_epochs: std::mem::take(&mut state.retained_epochs),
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

    /// Takes the keys a path gave this member. Every node this member
    /// shares with the path's sender was replaced or blanked by that path, so
    /// an older key for one of them is dropped.
    fn keep_path_keys(&mut self, sender_leaf: usize, steps: &[PathStep]) {
        if (self.my_leaf_index as usize) >= self.tree.leaf_count
            || sender_leaf >= self.tree.leaf_count
        {
            return;
        }
        let mine: HashSet<usize> =
            tree_math::direct_path(self.my_leaf_index as usize, self.tree.leaf_count)
                .into_iter()
                .collect();
        let senders: HashSet<usize> = tree_math::direct_path(sender_leaf, self.tree.leaf_count)
            .into_iter()
            .collect();
        wipe::retain(&mut self.path_private_keys, |node| {
            mine.contains(node) && !senders.contains(node)
        });
        for step in steps {
            if mine.contains(&step.node) {
                wipe::insert(
                    &mut self.path_private_keys,
                    step.node,
                    step.private_key.clone(),
                );
            }
        }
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
            return Err(GroupError::Invalid(
                "use SelfRemove instead of Remove for own leaf".into(),
            ));
        }
        if (target_leaf_index as usize) >= self.tree.leaf_count
            || self.tree.get_leaf(target_leaf_index as usize).is_none()
        {
            return Err(GroupError::Invalid(
                "Remove target leaf is invalid or blank".into(),
            ));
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

    pub fn commit(
        &mut self,
        commit_exporter_label: Option<(&str, &[u8])>,
    ) -> Result<CommitResult, GroupError> {
        // RFC 9420 section 12.2: a commit never removes its own committer.
        // Checked before anything changes, so a refusal leaves the group as
        // it was.
        if (self.my_leaf_index as usize) >= self.tree.leaf_count
            || self.tree.get_leaf(self.my_leaf_index as usize).is_none()
            || self.pending_proposals.iter().any(|p| {
                matches!(p.proposal, Proposal::SelfRemove)
                    && p.sender_leaf_index == self.my_leaf_index
            })
        {
            return Err(GroupError::Invalid(
                "a commit cannot remove the member who makes it".into(),
            ));
        }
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

        let my_leaf = self.my_leaf_index as usize;
        let new_leaf_indices: HashSet<usize> =
            added_members.iter().map(|(l, _)| *l as usize).collect();

        let mut path_secrets: Option<PathSecrets> = None;
        let update_path = if needs_path {
            let mut new_enc_kp = crypto::x25519_generate();
            let prev_leaf = self.tree.get_leaf(my_leaf).cloned();
            let sig_pub = crypto::ed25519_public_from_private(&self.signing_private_key)?;
            let signing_key = zeroize::Zeroizing::new(self.signing_private_key.clone());
            let group_id = self.group_context.group_id.clone();
            let leaf_index = self.my_leaf_index;
            let leaf_public = new_enc_kp.public_key.clone();
            let mut path_ctx = self.group_context.clone();
            path_ctx.epoch += 1;

            let sealed = treekem::seal_update_path(
                &mut self.tree,
                my_leaf,
                &crypto::random_bytes(crypto::HASH_LEN),
                &new_leaf_indices,
                |parent_hash| {
                    build_leaf_node(
                        leaf_public,
                        sig_pub,
                        prev_leaf
                            .as_ref()
                            .and_then(|l| match &l.credential {
                                Credential::Basic(b) => Some(b.clone()),
                                _ => None,
                            })
                            .unwrap_or_default(),
                        LeafNodeSource::Commit,
                        &signing_key,
                        Some(&group_id),
                        Some(leaf_index),
                        Some(parent_hash),
                        prev_leaf
                            .as_ref()
                            .map(|l| l.capabilities.clone())
                            .unwrap_or_default(),
                        prev_leaf
                            .as_ref()
                            .map(|l| l.extensions.clone())
                            .unwrap_or_default(),
                        None,
                    )
                },
                |tree| {
                    path_ctx.tree_hash = tree.tree_hash().to_vec();
                    path_ctx.to_tls_bytes()
                },
            )?;
            wipe::replace(
                &mut self.encryption_private_key,
                std::mem::take(&mut new_enc_kp.private_key),
            );
            // The whole direct path is new, so no older key on it holds.
            wipe::clear(&mut self.path_private_keys);
            for step in &sealed.secrets.steps {
                wipe::insert(
                    &mut self.path_private_keys,
                    step.node,
                    step.private_key.clone(),
                );
            }
            path_secrets = Some(sealed.secrets);
            Some(sealed.update_path)
        } else {
            None
        };

        let commit = Commit {
            proposals: proposal_or_refs,
            update_path: update_path.clone(),
        };
        let commit_bytes = commit.to_tls_bytes();

        let commit_secret = zeroize::Zeroizing::new(match &path_secrets {
            Some(secrets) => secrets.commit_secret.clone(),
            None => vec![0u8; crypto::HASH_LEN],
        });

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
        wipe::replace(
            &mut self.init_secret,
            self.epoch_secrets.init_secret.clone(),
        );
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
            Some(self.build_welcome(&added_members, path_secrets.as_ref(), &confirmation_tag)?)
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
        committer_path: Option<&PathSecrets>,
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

        let welcome_key = zeroize::Zeroizing::new(crypto::expand_with_label(
            &self.epoch_secrets.welcome_secret,
            "key",
            &[],
            crypto::AEAD_KEY_LEN,
        )?);
        let welcome_nonce = zeroize::Zeroizing::new(crypto::expand_with_label(
            &self.epoch_secrets.welcome_secret,
            "nonce",
            &[],
            crypto::AEAD_NONCE_LEN,
        )?);
        let encrypted_group_info =
            crypto::aead_encrypt(&welcome_key, &welcome_nonce, &[], &gi.to_tls_bytes())?;

        let mut secrets = Vec::with_capacity(added.len());
        for (leaf_idx, kp) in added {
            // The secret of the lowest node above both the committer and
            // the new member, which is always on the committer's filtered path.
            let joiner_path = tree_math::direct_path(*leaf_idx as usize, self.tree.leaf_count);
            let ps = committer_path.and_then(|path| {
                path.steps
                    .iter()
                    .find(|step| joiner_path.contains(&step.node))
                    .map(|step| step.path_secret.clone())
            });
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
        let ciphertext =
            crypto::aead_encrypt(&kng.key, &guarded_nonce, &content_aad, pmc.as_slice())?;

        let mut sender_data = TlsWriter::with_capacity(12);
        sender_data.put_u32(self.my_leaf_index);
        sender_data.put_u32(kng.generation);
        sender_data.put_bytes(&reuse_guard);

        let sample = &ciphertext[..ciphertext.len().min(crypto::HASH_LEN)];
        let sd_key = zeroize::Zeroizing::new(crypto::expand_with_label(
            &self.epoch_secrets.sender_data_secret,
            "key",
            sample,
            crypto::AEAD_KEY_LEN,
        )?);
        let sd_nonce = zeroize::Zeroizing::new(crypto::expand_with_label(
            &self.epoch_secrets.sender_data_secret,
            "nonce",
            sample,
            crypto::AEAD_NONCE_LEN,
        )?);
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
            wf => Err(GroupError::Invalid(format!(
                "unexpected wire format {wf:?}"
            ))),
        }
    }

    fn process_private_message(
        &mut self,
        payload: &[u8],
        policy: Option<CommitPolicyFn<'_>>,
    ) -> Result<DecryptedMessage, GroupError> {
        let pm = decode_whole(payload, PrivateMessage::decode_tls)?;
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

        // The keys are used up on a copy, kept only once the signature holds.
        // Every member can derive every sender's message keys, so a message
        // that opens proves only that a member made it, not which one: kept
        // any sooner, a forged or damaged message naming a sender would spend
        // the key that sender's real message needs. A commit keeps nothing:
        // one that holds starts an epoch with keys of its own.
        let mut secret_tree = self.secret_tree.clone();
        let mut sent_keys = self.sent_keys.clone();
        let (sender_leaf, pmc_plain) = open_private_message(
            &pm,
            &self.epoch_secrets.sender_data_secret,
            &self.tree,
            &mut secret_tree,
            Some((self.my_leaf_index, &mut sent_keys)),
        )?;

        let mut pr = TlsReader::new(&pmc_plain);
        match pm.content_type {
            ContentType::Application => {
                let app_data = pr.read_opaque_varint()?;
                let signature = pr.read_opaque_varint()?;
                while pr.has_remaining() {
                    if pr.read_u8()? != 0 {
                        return Err(GroupError::Invalid(
                            "non-zero PrivateMessageContent padding".into(),
                        ));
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
                if !crypto::verify_with_label(
                    &leaf.signature_key,
                    "FramedContentTBS",
                    &tbs,
                    &signature,
                ) {
                    return Err(GroupError::Undecryptable(
                        "Invalid FramedContentTBS signature on application message".into(),
                    ));
                }
                self.secret_tree = secret_tree;
                self.sent_keys = sent_keys;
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
                if !crypto::verify_with_label(
                    &leaf.signature_key,
                    "FramedContentTBS",
                    &tbs,
                    &signature,
                ) {
                    return Err(GroupError::Undecryptable(
                        "Invalid proposal signature".into(),
                    ));
                }
                self.secret_tree = secret_tree;
                self.sent_keys = sent_keys;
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
        let pm = decode_whole(payload, PublicMessage::decode_tls)?;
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
                // Cordn adds members by Welcome only. A commit from outside
                // the group (RFC 9420 section 12.4.3.2) has no membership tag
                // and no member's signature, so nothing here could tell a
                // real one from one anybody made up.
                if pm.sender.sender_type != SenderType::Member {
                    return Err(GroupError::Invalid(
                        "commits from non-members are not supported".into(),
                    ));
                }
                let tag = pm.confirmation_tag.clone().ok_or_else(|| {
                    GroupError::Invalid("PublicMessage commit missing confirmation_tag".into())
                })?;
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
                self.process_commit_with_rollback(
                    &pm.content,
                    pm.sender.leaf_index,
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
                    return Err(GroupError::Undecryptable(
                        "Invalid proposal signature".into(),
                    ));
                }
                let mtag = pm.membership_tag.as_deref().ok_or_else(|| {
                    GroupError::Invalid("PublicMessage proposal missing membership_tag".into())
                })?;
                let mut tbm = TlsWriter::default();
                tbm.put_bytes(&tbs);
                tbm.put_opaque_varint(&pm.signature);
                let expected =
                    crypto::hmac_sha256(&self.epoch_secrets.membership_key, tbm.as_slice());
                if !crypto::constant_time_eq(mtag, &expected) {
                    return Err(GroupError::Undecryptable(
                        "Invalid proposal membership_tag".into(),
                    ));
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

    fn decrypt_former_epoch(
        &mut self,
        pm: &PrivateMessage,
    ) -> Result<DecryptedMessage, GroupError> {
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
            return Err(GroupError::Undecryptable(
                "Invalid former-epoch signature".into(),
            ));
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
        // Every commit is a member's and carries that member's signature.
        // What the commit holds never excuses it: a commit that removes this
        // member returns below before its confirmation tag can be checked,
        // so the signature and the policy are all that vouch for it.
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
            return Err(GroupError::Undecryptable(
                "Invalid commit FramedContentTBS signature".into(),
            ));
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

        // RFC 9420 section 12.2: a member's commit holds no ExternalInit.
        if resolved
            .iter()
            .any(|p| matches!(p.proposal, Proposal::ExternalInit { .. }))
        {
            return Err(GroupError::Invalid(
                "ExternalInit is not allowed in a member's commit".into(),
            ));
        }

        // Cordn spec §2.3 / RFC 9420 §12.4.2: Credential continuity.
        // The credential of a leaf does not change while that leaf is in the group.
        // Check both Update proposals and UpdatePath against the pre-commit ratchet tree.
        for pending in &resolved {
            if let Proposal::Update { leaf_node } = &pending.proposal {
                let current_leaf = self
                    .tree
                    .get_leaf(pending.sender_leaf_index as usize)
                    .ok_or_else(|| {
                        GroupError::Invalid("Update proposal target leaf is blank".into())
                    })?;
                if leaf_node.credential != current_leaf.credential {
                    return Err(GroupError::Invalid(
                        "Update proposal cannot change leaf credential".into(),
                    ));
                }
            }
        }
        if let Some(up) = &commit.update_path
            && up.leaf_node.credential != sender_leaf_ref.credential
        {
            return Err(GroupError::Invalid(
                "UpdatePath cannot change leaf credential".into(),
            ));
        }

        let summaries: Vec<ProposalSummary> = resolved
            .iter()
            .map(|p| summarize_proposal(&p.proposal, &self.tree))
            .collect();
        if let Some(pol) = policy {
            let sender_id = self.member_identity_hex(sender_leaf);
            if !pol(sender_leaf, sender_id.as_deref(), &summaries) {
                return Err(GroupError::PolicyRejected {
                    sender_leaf,
                    proposals: summaries,
                });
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
        // RFC 9420 section 12.2: a commit never removes its own committer.
        if (sender_leaf as usize) >= self.tree.leaf_count
            || self.tree.get_leaf(sender_leaf as usize).is_none()
        {
            return Err(GroupError::Invalid(
                "a commit cannot remove the member who makes it".into(),
            ));
        }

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

        let mut commit_secret = zeroize::Zeroizing::new(vec![0u8; crypto::HASH_LEN]);
        if let Some(up) = &commit.update_path {
            if !up
                .leaf_node
                .verify_signature(Some(&self.group_context.group_id), Some(sender_leaf))
            {
                return Err(GroupError::Invalid(
                    "Invalid LeafNode signature in UpdatePath".into(),
                ));
            }
            if self.enforce_lifetimes
                && let Some(lt) = up.leaf_node.lifetime
            {
                let now = now_unix_secs() as u64;
                if now < lt.not_before || now > lt.not_after {
                    return Err(GroupError::Invalid("LeafNode lifetime invalid".into()));
                }
            }
            treekem::merge_update_path(&mut self.tree, sender_leaf as usize, up)?;

            let mut path_ctx = self.group_context.clone();
            path_ctx.epoch += 1;
            path_ctx.tree_hash = self.tree.tree_hash().to_vec();
            let mut opened = treekem::open_update_path(
                &self.tree,
                sender_leaf as usize,
                self.my_leaf_index as usize,
                &up.nodes,
                &path_ctx.to_tls_bytes(),
                &new_leaves_in_commit,
                &self.encryption_private_key,
                &self.path_private_keys,
            )?;
            self.keep_path_keys(sender_leaf as usize, &opened.steps);
            *commit_secret = std::mem::take(&mut opened.commit_secret);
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
        let eff_init = self.init_secret.clone();

        self.epoch_secrets = schedule::derive_epoch_secrets(
            &self.group_context.to_tls_bytes(),
            &commit_secret,
            &eff_init,
            &psk_secret,
        )?;
        wipe::replace(
            &mut self.init_secret,
            self.epoch_secrets.init_secret.clone(),
        );
        self.secret_tree =
            SecretTree::new(&self.epoch_secrets.encryption_secret, self.tree.leaf_count);
        self.push_retained_epoch(retained_for_this_epoch);

        let expected_tag =
            compute_confirmation_tag(&self.epoch_secrets.confirmation_key, &new_confirmed);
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
                let current_leaf = self
                    .tree
                    .get_leaf(sender_leaf as usize)
                    .ok_or_else(|| GroupError::Invalid("Update target leaf is blank".into()))?;
                if current_leaf.credential != leaf_node.credential {
                    return Err(GroupError::Invalid(
                        "Update proposal cannot change leaf credential".into(),
                    ));
                }
                if !leaf_node
                    .verify_signature(Some(&self.group_context.group_id), Some(sender_leaf))
                {
                    return Err(GroupError::Invalid(
                        "Invalid Update LeafNode signature".into(),
                    ));
                }
                self.tree
                    .update_leaf(sender_leaf as usize, leaf_node.clone());
            }
            Proposal::GroupContextExtensions { extensions } => {
                for ext in extensions {
                    let ok = DEFAULT_RFC_EXTENSION_TYPES.contains(&ext.extension_type)
                        || self.known_extension_types.contains(&ext.extension_type)
                        || (0..self.tree.leaf_count).all(|i| {
                            self.tree.get_leaf(i).is_none_or(|l| {
                                l.capabilities.extensions.contains(&ext.extension_type)
                            })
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
            return Err(GroupError::Invalid(
                "Invalid Add KeyPackage signature".into(),
            ));
        }
        let ln = &kp.leaf_node;
        if self.enforce_lifetimes
            && let Some(lt) = ln.lifetime
        {
            let now = now_unix_secs() as u64;
            if now < lt.not_before || now > lt.not_after {
                return Err(GroupError::Invalid(
                    "Add KeyPackage lifetime expired".into(),
                ));
            }
        }
        if !ln.capabilities.versions.contains(&1) || !ln.capabilities.ciphersuites.contains(&1) {
            return Err(GroupError::Invalid(
                "Add KeyPackage missing v1/0x0001".into(),
            ));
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
        let Some(req) = RequiredCapabilities::from_extensions(&self.group_context.extensions)
        else {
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

/// Reads all of `bytes` as one value. Bytes left over mean this is not the
/// encoding of one, and it is refused: read past them, the same message
/// could arrive in any number of spellings.
fn decode_whole<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut TlsReader<'_>) -> Result<T, TlsError>,
) -> Result<T, GroupError> {
    let mut r = TlsReader::new(bytes);
    let value = read(&mut r)?;
    if r.has_remaining() {
        return Err(TlsError::TrailingBytes(r.remaining()).into());
    }
    Ok(value)
}

fn open_private_message(
    pm: &PrivateMessage,
    sender_data_secret: &[u8],
    tree: &RatchetTree,
    secret_tree: &mut SecretTree,
    mut own_sent: Option<(u32, &mut BTreeMap<u32, KeyNonceGeneration>)>,
) -> Result<(u32, Vec<u8>), GroupError> {
    let sample = &pm.ciphertext[..pm.ciphertext.len().min(crypto::HASH_LEN)];
    let sd_key = zeroize::Zeroizing::new(crypto::expand_with_label(
        sender_data_secret,
        "key",
        sample,
        crypto::AEAD_KEY_LEN,
    )?);
    let sd_nonce = zeroize::Zeroizing::new(crypto::expand_with_label(
        sender_data_secret,
        "nonce",
        sample,
        crypto::AEAD_NONCE_LEN,
    )?);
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

    let kng =
        if let Some((own_leaf, sent)) = own_sent.as_mut() {
            if *own_leaf == sender_leaf {
                if let Some(k) = sent.remove(&generation) {
                    k
                } else {
                    match pm.content_type {
                        ContentType::Application => secret_tree
                            .application_key_nonce_for_generation(sender_leaf, generation)?,
                        ContentType::Commit | ContentType::Proposal => secret_tree
                            .handshake_key_nonce_for_generation(sender_leaf, generation)?,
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

    let mut guarded_nonce = kng.nonce.clone();
    for i in 0..REUSE_GUARD_LEN {
        guarded_nonce[i] ^= reuse_guard[i];
    }
    let content_aad = build_private_content_aad(
        &pm.group_id,
        pm.epoch,
        pm.content_type,
        &pm.authenticated_data,
    );
    let plaintext = crypto::aead_decrypt(&kng.key, &guarded_nonce, &content_aad, &pm.ciphertext)
        .map_err(|_| GroupError::Undecryptable("content AEAD decrypt failed".into()))?;
    Ok((sender_leaf, plaintext))
}

pub fn compute_confirmation_tag(
    confirmation_key: &[u8],
    confirmed_transcript_hash: &[u8],
) -> Vec<u8> {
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
                .and_then(|e| {
                    crate::mls::extensions::GroupMetadata::decode(&e.extension_data).ok()
                });
            ProposalSummary::GroupContextExtensions { new_metadata }
        }
        other => ProposalSummary::Other(format!("{:?}", other.proposal_type())),
    }
}

#[cfg(test)]
#[path = "../../tests/support/mutate.rs"]
mod mutate;

#[cfg(test)]
mod tests {
    use super::*;

    /// Alice at leaf 0 and Bob, whom she added, at leaf 1.
    fn pair() -> (MlsGroup, MlsGroup) {
        let mut alice = MlsGroup::create(
            b"alice".to_vec(),
            b"group".to_vec(),
            Vec::new(),
            Capabilities::default(),
            HashSet::new(),
        )
        .unwrap();
        let bundle = MlsGroup::generate_key_package(
            b"bob".to_vec(),
            Capabilities::default(),
            Vec::new(),
            None,
        )
        .unwrap();
        alice
            .propose_add(&bundle.key_package.to_tls_bytes())
            .unwrap();
        let added = alice.commit(None).unwrap();
        let bob = MlsGroup::process_welcome(
            added.welcome_bytes.as_deref().unwrap(),
            &bundle,
            None,
            HashSet::new(),
        )
        .unwrap();
        (alice, bob)
    }

    /// A member's commit, properly signed and tagged, that also carries that
    /// member's own leaving. The last leaf goes, the tree shrinks, and the
    /// path that follows is for a leaf that is no longer there.
    #[test]
    fn a_commit_that_removes_its_own_sender_is_refused() {
        let (mut alice, bob) = pair();
        let made = bob.clone().commit(None).unwrap();
        let mut commit = Commit::decode_tls(&mut TlsReader::new(&made.commit_bytes)).unwrap();
        assert!(commit.update_path.is_some());
        commit
            .proposals
            .push(ProposalOrRef::Inline(Proposal::SelfRemove));
        let commit_bytes = commit.to_tls_bytes();
        let tbs = build_commit_framed_content_tbs(
            &bob.group_context.group_id,
            bob.group_context.epoch,
            bob.my_leaf_index,
            &commit_bytes,
            &bob.group_context.to_tls_bytes(),
            WireFormat::PublicMessage,
        );
        let signature =
            crypto::sign_with_label(&bob.signing_private_key, "FramedContentTBS", &tbs).unwrap();
        let framed = frame_public_message_commit(
            &bob.group_context.group_id,
            bob.group_context.epoch,
            bob.my_leaf_index,
            &commit_bytes,
            &[7; 32],
            &signature,
            &bob.epoch_secrets.membership_key,
            &tbs,
        );

        let epoch = alice.group_context.epoch;
        match alice.process(&framed, None) {
            Err(GroupError::Invalid(why)) => assert!(why.contains("cannot remove"), "{why}"),
            other => panic!("not refused: {other:?}"),
        }
        assert_eq!(alice.group_context.epoch, epoch);
        assert!(alice.tree.get_leaf(1).is_some());
    }

    /// Alice at leaf 0 with Bob and Carol, whom she added in one commit.
    fn trio() -> (MlsGroup, MlsGroup, MlsGroup) {
        let mut alice = MlsGroup::create(
            b"alice".to_vec(),
            b"group".to_vec(),
            Vec::new(),
            Capabilities::default(),
            HashSet::new(),
        )
        .unwrap();
        let bundles: Vec<KeyPackageBundle> = [&b"bob"[..], b"carol"]
            .into_iter()
            .map(|name| {
                MlsGroup::generate_key_package(
                    name.to_vec(),
                    Capabilities::default(),
                    Vec::new(),
                    None,
                )
                .unwrap()
            })
            .collect();
        for bundle in &bundles {
            alice
                .propose_add(&bundle.key_package.to_tls_bytes())
                .unwrap();
        }
        let added = alice.commit(None).unwrap();
        let join = |bundle: &KeyPackageBundle| {
            MlsGroup::process_welcome(
                added.welcome_bytes.as_deref().unwrap(),
                bundle,
                None,
                HashSet::new(),
            )
            .unwrap()
        };
        let (bob, carol) = (join(&bundles[0]), join(&bundles[1]));
        (alice, bob, carol)
    }

    /// Bob writes messages in Alice's name. He can encrypt them, since every
    /// member can derive every sender's keys, but he cannot sign them. Carol
    /// turns them down, and that must not use up the keys Alice's own
    /// messages need, or Bob could make Alice unreadable to the group.
    #[test]
    fn a_message_forged_in_a_members_name_does_not_spend_their_keys() {
        let (mut alice, bob, mut carol) = trio();
        let mut forger = bob.clone();
        forger.my_leaf_index = alice.my_leaf_index;
        let forged: Vec<Vec<u8>> = (0..6)
            .map(|_| forger.encrypt(b"not alice", b"").unwrap())
            .collect();

        // Out of order, so the last one asks Carol to skip five keys ahead.
        for message in forged.iter().rev() {
            match carol.process(message, None) {
                Err(GroupError::Undecryptable(why)) => assert!(why.contains("signature"), "{why}"),
                other => panic!("a forged message was not refused: {other:?}"),
            }
        }
        assert!(
            carol.secret_tree.skipped_app().is_empty(),
            "refused messages left keys behind"
        );

        for text in [&b"first"[..], b"second", b"third"] {
            let real = alice.encrypt(text, b"").unwrap();
            let read = carol
                .process(&real, None)
                .expect("Alice's own message is still read");
            assert_eq!(read.content, text);
            assert_eq!(read.sender_leaf_index, alice.my_leaf_index);
        }
    }

    /// `commit_bytes` as a public commit from `member`: signed with their
    /// key and tagged with the group's membership key, as only a member can.
    /// The confirmation tag is whatever `tag` says.
    fn commit_from(member: &MlsGroup, commit_bytes: &[u8], tag: &[u8]) -> Vec<u8> {
        let tbs = build_commit_framed_content_tbs(
            &member.group_context.group_id,
            member.group_context.epoch,
            member.my_leaf_index,
            commit_bytes,
            &member.group_context.to_tls_bytes(),
            WireFormat::PublicMessage,
        );
        let signature =
            crypto::sign_with_label(&member.signing_private_key, "FramedContentTBS", &tbs).unwrap();
        frame_public_message_commit(
            &member.group_context.group_id,
            member.group_context.epoch,
            member.my_leaf_index,
            commit_bytes,
            tag,
            &signature,
            &member.epoch_secrets.membership_key,
            &tbs,
        )
    }

    /// What a member in good standing can do to the others with a commit.
    /// Bob's real commits are damaged, then signed and tagged properly, so
    /// each one passes every check an outsider's would fail and reaches the
    /// code that applies proposals and merges the path. Unless it removes
    /// her, Alice must turn each one down without a panic, stay exactly as
    /// she was, and still take Bob's real commit afterwards.
    #[test]
    fn a_members_damaged_commit_is_refused_without_harm() {
        let (alice, bob, carol) = trio();
        let dave = MlsGroup::generate_key_package(
            b"dave".to_vec(),
            Capabilities::default(),
            Vec::new(),
            None,
        )
        .unwrap();
        let made: Vec<CommitResult> = vec![
            bob.clone().commit(None).unwrap(),
            {
                let mut bob = bob.clone();
                bob.propose_remove(carol.my_leaf_index).unwrap();
                bob.commit(None).unwrap()
            },
            {
                let mut bob = bob.clone();
                bob.propose_add(&dave.key_package.to_tls_bytes()).unwrap();
                bob.commit(None).unwrap()
            },
            {
                let mut bob = bob.clone();
                bob.propose_remove(carol.my_leaf_index).unwrap();
                bob.propose_add(&dave.key_package.to_tls_bytes()).unwrap();
                bob.propose_group_context_extensions(Vec::new());
                bob.commit(None).unwrap()
            },
        ];
        let bodies: Vec<Vec<u8>> = made.iter().map(|m| m.commit_bytes.clone()).collect();
        for result in &made {
            alice
                .clone()
                .process(&result.framed_commit_bytes, None)
                .expect("Bob's real commit");
        }
        let tree_before = alice.tree.to_tls_bytes();
        let context_before = alice.group_context.to_tls_bytes();

        mutate::fuzz("member commits", &bodies, 3_000, |body, which| {
            if body == bodies[which].as_slice() {
                return;
            }
            let mut receiver = alice.clone();
            match receiver.process(&commit_from(&bob, body, &[7; 32]), None) {
                // The damage can turn Bob's commit into one that removes
                // Alice. He signed it, and the member a commit removes has
                // no key to check its confirmation tag with, so she goes.
                Ok(applied) if applied.removed_self => return,
                Ok(_) => panic!("a commit with a made-up confirmation tag was applied"),
                Err(_) => {}
            }
            assert_eq!(
                receiver.tree.to_tls_bytes(),
                tree_before,
                "a refused commit changed the tree"
            );
            assert_eq!(receiver.group_context.to_tls_bytes(), context_before);
            assert!(
                receiver.pending_proposals.is_empty(),
                "a refused commit left proposals behind"
            );
            receiver
                .process(&made[which].framed_commit_bytes, None)
                .expect("Bob's real commit, after a damaged one was refused");
        });
    }

    #[test]
    fn a_member_cannot_commit_their_own_leaving() {
        let (_, mut bob) = pair();
        let before = bob.tree.to_tls_bytes();
        bob.pending_proposals.push(PendingProposal {
            proposal: Proposal::SelfRemove,
            sender_leaf_index: bob.my_leaf_index,
            authenticated_content_bytes: None,
        });
        bob.propose_group_context_extensions(Vec::new());
        assert!(matches!(bob.commit(None), Err(GroupError::Invalid(_))));
        assert_eq!(bob.tree.to_tls_bytes(), before);
    }
}
