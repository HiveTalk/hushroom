//! Cordn <-> `ts-mls` ClientState / KeyPackageBundle binary codecs, StateEnvelope,
//! AdminPolicy, and high-level `CordnMls` / `CordnGroup` wrapper.

use crate::mls::crypto;
pub use crate::mls::extensions::GroupMetadata;
use crate::mls::extensions::{
    APP_DATA_DICTIONARY_EXTENSION_TYPE, Extension, GROUP_METADATA_EXTENSION_TYPE,
    last_resort_extension,
};
use crate::mls::group::{
    CommitResult, GroupError, MlsGroup, MlsGroupState, PendingProposal, RetainedEpochReceiverData,
    compute_confirmation_tag,
};
use crate::mls::messages::{KeyPackageBundle, MlsKeyPackage, Proposal, ProposalSummary};
use crate::mls::schedule::{self, EpochSecrets, GroupContext, SenderRatchetState};
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use crate::mls::tree::{Capabilities, RatchetTree};
use crate::mls::tree_math;
use std::collections::{BTreeMap, HashSet};

pub const EXPORTER_LABEL_CORDN: &str = "cordn";
pub const EXPORTER_CTX_GROUP_PAYLOAD: &[u8] = b"group-payload";
pub const EXPORTER_CTX_ENCRYPTED_MEDIA: &[u8] = b"encrypted-media";
pub const EXPORTER_CTX_E2EE_CALL: &[u8] = b"e2ee-call";

#[derive(Clone, Debug)]
pub struct GeneratedKeyPackage {
    pub kp_bytes: Vec<u8>,
    pub kp_ref_hex: String,
    pub bundle_bytes: Vec<u8>,
    pub is_last_resort: bool,
}

crate::mls::wipe::wipe_on_drop!(GeneratedKeyPackage { bundle_bytes });

#[derive(Clone, Debug)]
pub struct KeyPackageInfo {
    pub identity_hex: String,
    pub kp_ref_hex: String,
    pub is_last_resort: bool,
    pub cipher_suite: u16,
    pub advertised_extensions: Vec<u16>,
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
}

// --- KeyPackageBundleCodec (ts-mls privateKeyPackageEncoder layout) ---

pub fn encode_key_package_bundle(bundle: &KeyPackageBundle) -> Result<Vec<u8>, GroupError> {
    let mut w = TlsWriter::default();
    w.put_opaque_varint(&bundle.init_private_key);
    w.put_opaque_varint(&bundle.encryption_private_key);
    let pkcs8 = zeroize::Zeroizing::new(crypto::ed25519_pkcs8(&bundle.signature_private_key)?);
    w.put_opaque_varint(&pkcs8);
    Ok(w.into_bytes())
}

pub fn decode_key_package_bundle(
    kp_bytes: &[u8],
    bundle_bytes: &[u8],
) -> Result<KeyPackageBundle, GroupError> {
    let mut r = TlsReader::new(bundle_bytes);
    let init_private_key = r.read_opaque_varint()?;
    let encryption_private_key = r.read_opaque_varint()?;
    let sig_raw = r.read_opaque_varint()?;
    if r.has_remaining() {
        return Err(GroupError::Invalid(
            "trailing bytes in KeyPackageBundle".into(),
        ));
    }
    let seed = crypto::ed25519_seed_from_any(&sig_raw)?;
    let mut sig_kp = crypto::ed25519_keypair_from_seed(&seed);
    let key_package = MlsKeyPackage::decode_tls(&mut TlsReader::new(kp_bytes))?;
    Ok(KeyPackageBundle {
        key_package,
        init_private_key,
        encryption_private_key,
        signature_private_key: std::mem::take(&mut sig_kp.private_key),
    })
}

// --- TsMlsClientStateCodec (v2.0.0-rc.13 clientStateEncoder) ---

#[derive(Clone, Debug, Default)]
pub struct ClientStateExtras {
    pub joiner_secret: Vec<u8>,
    pub welcome_secret: Vec<u8>,
    pub epoch_secret: Vec<u8>,
    pub removed: bool,
    pub retained_exporter_secrets: BTreeMap<u64, Vec<u8>>,
}

crate::mls::wipe::wipe_on_drop!(ClientStateExtras {
    joiner_secret,
    welcome_secret,
    epoch_secret,
    retained_exporter_secrets,
});

pub fn export_ts_mls_client_state(
    state: &MlsGroupState,
    removed: bool,
) -> Result<Vec<u8>, GroupError> {
    let mut w = TlsWriter::default();
    state.group_context.encode_tls(&mut w);
    w.put_bytes(&state.tree_bytes);

    w.put_opaque_varint(&state.epoch_secrets.sender_data_secret);
    w.put_opaque_varint(&state.epoch_secrets.exporter_secret);
    w.put_opaque_varint(&state.epoch_secrets.external_secret);
    w.put_opaque_varint(&state.epoch_secrets.confirmation_key);
    w.put_opaque_varint(&state.epoch_secrets.membership_key);
    w.put_opaque_varint(&state.epoch_secrets.resumption_psk);
    w.put_opaque_varint(&state.epoch_secrets.epoch_authenticator);
    w.put_opaque_varint(&state.init_secret);

    let tree = RatchetTree::decode_tls(&mut TlsReader::new(&state.tree_bytes))?;
    let leaf_width = tree_math::padded_leaf_width(tree.leaf_count);
    let mut node_secrets = state.node_secrets.clone();
    if node_secrets.is_empty() && !state.encryption_secret.is_empty() && tree.leaf_count > 0 {
        node_secrets.insert(
            tree_math::root(tree.leaf_count),
            state.encryption_secret.clone(),
        );
    }
    write_secret_tree(
        &mut w,
        leaf_width,
        &node_secrets,
        &state.sender_ratchet_states,
        &state.skipped_application_secrets,
        &state.skipped_handshake_secrets,
    );

    w.put_u32(state.my_leaf_index);
    let mut keys: BTreeMap<u32, Vec<u8>> = state
        .path_private_keys
        .iter()
        .map(|(&k, v)| (k as u32, v.clone()))
        .collect();
    keys.insert(
        tree_math::leaf_to_node(state.my_leaf_index as usize) as u32,
        state.encryption_private_key.clone(),
    );
    write_number_record_u32(&mut w, &keys);

    let sig_pkcs8 = crypto::ed25519_pkcs8(&state.signing_private_key)?;
    w.put_opaque_varint(&sig_pkcs8);

    // Unapplied proposals sorted by refHash
    let mut prop_entries: Vec<(Vec<u8>, &PendingProposal)> = state
        .pending_proposals
        .iter()
        .map(|p| {
            let val = p
                .authenticated_content_bytes
                .clone()
                .unwrap_or_else(|| p.proposal.to_tls_bytes());
            (
                crypto::ref_hash("MLS 1.0 Proposal Reference", &val).to_vec(),
                p,
            )
        })
        .collect();
    prop_entries.sort_by(|a, b| a.0.cmp(&b.0));
    w.put_vector_varint_fn(|up| {
        for (rhash, p) in prop_entries {
            up.put_opaque_varint(&rhash);
            p.proposal.encode_tls(up);
            up.put_u8(1);
            up.put_u32(p.sender_leaf_index);
        }
    });

    let ctag = compute_confirmation_tag(
        &state.epoch_secrets.confirmation_key,
        &state.group_context.confirmed_transcript_hash,
    );
    w.put_opaque_varint(&ctag);

    // Historical receiver data, ascending epoch
    let mut hist_sorted = state.retained_epochs.clone();
    hist_sorted.sort_by_key(|r| r.epoch);
    w.put_vector_varint_fn(|hist| {
        for r in hist_sorted {
            hist.put_u64(r.epoch);
            hist.put_opaque_varint(&r.resumption_psk);
            if let Ok(htree) = RatchetTree::decode_tls(&mut TlsReader::new(&r.tree_bytes)) {
                let h_width = tree_math::padded_leaf_width(htree.leaf_count);
                let mut h_nodes = r.node_secrets.clone();
                if h_nodes.is_empty() && !r.encryption_secret.is_empty() && htree.leaf_count > 0 {
                    h_nodes.insert(
                        tree_math::root(htree.leaf_count),
                        r.encryption_secret.clone(),
                    );
                }
                write_secret_tree(
                    hist,
                    h_width,
                    &h_nodes,
                    &r.sender_ratchet_states,
                    &r.skipped_application_secrets,
                    &BTreeMap::new(),
                );
            }
            hist.put_bytes(&r.tree_bytes);
            hist.put_opaque_varint(&r.sender_data_secret);
            r.group_context.encode_tls(hist);
        }
    });

    w.put_opaque_varint(if removed {
        b"removedFromGroup"
    } else {
        b"active"
    });

    w.put_vector_varint_fn(|cache| {
        for _ in 0..tree_math::node_count(leaf_width) {
            cache.put_u8(0);
        }
    });

    Ok(w.into_bytes())
}

pub fn import_ts_mls_client_state(
    bytes: &[u8],
    extras: &ClientStateExtras,
) -> Result<(MlsGroupState, bool), GroupError> {
    let mut r = TlsReader::new(bytes);
    let group_context = GroupContext::decode_tls(&mut r)?;
    let tree_inner = r.read_opaque_varint()?;
    let mut tw = TlsWriter::default();
    tw.put_opaque_varint(&tree_inner);
    let tree_bytes = tw.into_bytes();
    let tree = RatchetTree::decode_tls(&mut TlsReader::new(&tree_bytes))?;

    let sender_data_secret = r.read_opaque_varint()?;
    let exporter_secret = r.read_opaque_varint()?;
    let external_secret = r.read_opaque_varint()?;
    let confirmation_key = r.read_opaque_varint()?;
    let membership_key = r.read_opaque_varint()?;
    let resumption_psk = r.read_opaque_varint()?;
    let epoch_authenticator = r.read_opaque_varint()?;
    let init_secret = r.read_opaque_varint()?;

    let st = read_secret_tree(&mut r)?;
    let my_leaf_index = r.read_u32()?;
    let priv_keys = read_number_record_u32(&mut r)?;
    let own_node = tree_math::leaf_to_node(my_leaf_index as usize) as u32;
    let encryption_private_key = priv_keys
        .get(&own_node)
        .cloned()
        .ok_or_else(|| GroupError::Invalid("ClientState lacks own leaf HPKE private key".into()))?;
    let path_private_keys: BTreeMap<usize, Vec<u8>> = priv_keys
        .into_iter()
        .filter(|(k, _)| *k != own_node)
        .map(|(k, v)| (k as usize, v))
        .collect();

    let sig_raw = r.read_opaque_varint()?;
    let seed = crypto::ed25519_seed_from_any(&sig_raw)?;
    let signing_private_key =
        std::mem::take(&mut crypto::ed25519_keypair_from_seed(&seed).private_key);

    let up_bytes = r.read_opaque_varint()?;
    let mut up_r = TlsReader::new(&up_bytes);
    let mut pending_proposals = Vec::new();
    while up_r.has_remaining() {
        let _ref_bytes = up_r.read_opaque_varint()?;
        let proposal = Proposal::decode_tls(&mut up_r)?;
        let has_sender = up_r.read_u8()?;
        let sender = if has_sender == 1 {
            up_r.read_u32()?
        } else {
            my_leaf_index
        };
        pending_proposals.push(PendingProposal {
            proposal,
            sender_leaf_index: sender,
            authenticated_content_bytes: None,
        });
    }

    let confirmation_tag = r.read_opaque_varint()?;
    let mut interim_in = TlsWriter::default();
    interim_in.put_bytes(&group_context.confirmed_transcript_hash);
    interim_in.put_opaque_varint(&confirmation_tag);
    let interim_transcript_hash = crypto::sha256(interim_in.as_slice()).to_vec();

    let hist_bytes = r.read_opaque_varint()?;
    let mut hr = TlsReader::new(&hist_bytes);
    let mut retained_epochs = Vec::new();
    while hr.has_remaining() {
        let h_epoch = hr.read_u64()?;
        let h_psk = hr.read_opaque_varint()?;
        let h_st = read_secret_tree(&mut hr)?;
        let h_tree_inner = hr.read_opaque_varint()?;
        let mut htw = TlsWriter::default();
        htw.put_opaque_varint(&h_tree_inner);
        let h_tree_bytes = htw.into_bytes();
        let h_sender_data = hr.read_opaque_varint()?;
        let h_ctx = GroupContext::decode_tls(&mut hr)?;
        let h_root = tree_math::root(h_st.leaf_width.max(1));
        retained_epochs.push(RetainedEpochReceiverData {
            epoch: h_epoch,
            sender_data_secret: h_sender_data,
            encryption_secret: h_st.node_secrets.get(&h_root).cloned().unwrap_or_default(),
            exporter_secret: extras
                .retained_exporter_secrets
                .get(&h_epoch)
                .cloned()
                .unwrap_or_default(),
            resumption_psk: h_psk,
            group_context: h_ctx,
            tree_bytes: h_tree_bytes,
            sender_ratchet_states: h_st.senders,
            skipped_application_secrets: h_st.skipped_app,
            node_secrets: h_st.node_secrets,
        });
    }

    let active_bytes = r.read_opaque_varint()?;
    let active_str = std::str::from_utf8(&active_bytes).unwrap_or("active");
    if active_str == "suspendedPendingReinit" {
        let _ = r.read_opaque_varint()?;
        let _ = r.read_u16()?;
        let _ = r.read_u16()?;
        let _ = r.read_opaque_varint()?;
    }
    if r.has_remaining() {
        let _ = r.read_opaque_varint()?; // treeHashCache
    }
    if r.has_remaining() {
        return Err(GroupError::Invalid(format!(
            "trailing {} bytes in ts-mls ClientState",
            r.remaining()
        )));
    }

    let ts_root = tree_math::root(st.leaf_width.max(1));
    let our_root = tree_math::root(tree.leaf_count);
    let root = if st.node_secrets.contains_key(&ts_root) {
        ts_root
    } else {
        our_root
    };
    let enc_sec = st.node_secrets.get(&root).cloned().unwrap_or_default();

    let state = MlsGroupState {
        group_context,
        tree_bytes,
        my_leaf_index,
        epoch_secrets: EpochSecrets {
            joiner_secret: extras.joiner_secret.clone(),
            welcome_secret: extras.welcome_secret.clone(),
            epoch_secret: extras.epoch_secret.clone(),
            sender_data_secret,
            encryption_secret: enc_sec.clone(),
            exporter_secret,
            epoch_authenticator,
            external_secret,
            confirmation_key,
            membership_key,
            resumption_psk,
            init_secret: init_secret.clone(),
        },
        init_secret,
        signing_private_key,
        encryption_private_key,
        interim_transcript_hash,
        encryption_secret: enc_sec,
        sender_ratchet_states: st.senders,
        path_private_keys,
        pending_proposals,
        node_secrets: st.node_secrets,
        skipped_application_secrets: st.skipped_app,
        skipped_handshake_secrets: st.skipped_hs,
        retained_epochs,
    };
    Ok((state, active_str == "removedFromGroup"))
}

struct ReadSecretTree {
    leaf_width: usize,
    node_secrets: BTreeMap<usize, Vec<u8>>,
    senders: BTreeMap<u32, SenderRatchetState>,
    skipped_app: BTreeMap<(u32, u32), Vec<u8>>,
    skipped_hs: BTreeMap<(u32, u32), Vec<u8>>,
}

fn write_secret_tree(
    w: &mut TlsWriter,
    leaf_width: usize,
    node_secrets: &BTreeMap<usize, Vec<u8>>,
    senders: &BTreeMap<u32, SenderRatchetState>,
    skipped_app: &BTreeMap<(u32, u32), Vec<u8>>,
    skipped_hs: &BTreeMap<(u32, u32), Vec<u8>>,
) {
    w.put_u32(leaf_width as u32);
    let ns_u32: BTreeMap<u32, Vec<u8>> = node_secrets
        .iter()
        .map(|(&k, v)| (k as u32, v.clone()))
        .collect();
    write_number_record_u32(w, &ns_u32);

    let mut leaves: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    for (&leaf, st) in senders {
        let mut node_w = TlsWriter::default();
        let hs_skips: BTreeMap<u32, Vec<u8>> = skipped_hs
            .iter()
            .filter(|((l, _), _)| *l == leaf)
            .map(|((_, g), s)| (*g, s.clone()))
            .collect();
        let app_skips: BTreeMap<u32, Vec<u8>> = skipped_app
            .iter()
            .filter(|((l, _), _)| *l == leaf)
            .map(|((_, g), s)| (*g, s.clone()))
            .collect();
        write_generation_secret(
            &mut node_w,
            &st.handshake_secret,
            st.handshake_generation,
            &hs_skips,
        );
        write_generation_secret(
            &mut node_w,
            &st.application_secret,
            st.application_generation,
            &app_skips,
        );
        leaves.insert(
            tree_math::leaf_to_node(leaf as usize) as u32,
            node_w.into_bytes(),
        );
    }
    w.put_vector_varint_fn(|rec| {
        for (node, raw) in leaves {
            rec.put_u32(node);
            rec.put_bytes(&raw);
        }
    });
}

fn write_generation_secret(
    w: &mut TlsWriter,
    secret: &[u8],
    generation: u32,
    unused: &BTreeMap<u32, Vec<u8>>,
) {
    w.put_opaque_varint(secret);
    w.put_u32(generation);
    write_number_record_u32(w, unused);
}

fn read_secret_tree(r: &mut TlsReader<'_>) -> Result<ReadSecretTree, TlsError> {
    let leaf_width = r.read_u32()? as usize;
    let ns_raw = read_number_record_u32(r)?;
    let node_secrets: BTreeMap<usize, Vec<u8>> =
        ns_raw.into_iter().map(|(k, v)| (k as usize, v)).collect();
    let rec_bytes = r.read_opaque_varint()?;
    let mut rec = TlsReader::new(&rec_bytes);
    let mut senders = BTreeMap::new();
    let mut skipped_app = BTreeMap::new();
    let mut skipped_hs = BTreeMap::new();
    while rec.has_remaining() {
        let node = rec.read_u32()? as usize;
        if !tree_math::is_leaf(node) {
            return Err(TlsError::InvalidValue(format!(
                "saved sender keys are filed under node {node}, which is not a leaf"
            )));
        }
        let leaf = tree_math::node_to_leaf(node) as u32;
        let hs = rec.read_opaque_varint()?;
        let hg = rec.read_u32()?;
        for (g, sec) in read_number_record_u32(&mut rec)? {
            skipped_hs.insert((leaf, g), sec);
        }
        let app = rec.read_opaque_varint()?;
        let ag = rec.read_u32()?;
        for (g, sec) in read_number_record_u32(&mut rec)? {
            skipped_app.insert((leaf, g), sec);
        }
        senders.insert(
            leaf,
            SenderRatchetState {
                handshake_secret: hs,
                handshake_generation: hg,
                application_secret: app,
                application_generation: ag,
            },
        );
    }
    Ok(ReadSecretTree {
        leaf_width,
        node_secrets,
        senders,
        skipped_app,
        skipped_hs,
    })
}

fn write_number_record_u32(w: &mut TlsWriter, m: &BTreeMap<u32, Vec<u8>>) {
    w.put_vector_varint_fn(|rec| {
        for (&k, v) in m {
            rec.put_u32(k);
            rec.put_opaque_varint(v);
        }
    });
}

fn read_number_record_u32(r: &mut TlsReader<'_>) -> Result<BTreeMap<u32, Vec<u8>>, TlsError> {
    let bytes = r.read_opaque_varint()?;
    let mut rec = TlsReader::new(&bytes);
    let mut out = BTreeMap::new();
    while rec.has_remaining() {
        let k = rec.read_u32()?;
        let v = rec.read_opaque_varint()?;
        out.insert(k, v);
    }
    Ok(out)
}

pub fn encode_state_envelope(ts_mls_client_state: &[u8], extras: &ClientStateExtras) -> Vec<u8> {
    let mut w = TlsWriter::default();
    w.put_u16(1);
    w.put_opaque_varint(ts_mls_client_state);
    w.put_vector_varint_fn(|e| {
        e.put_opaque_varint(&extras.joiner_secret);
        e.put_opaque_varint(&extras.welcome_secret);
        e.put_opaque_varint(&extras.epoch_secret);
        e.put_u8(if extras.removed { 1 } else { 0 });
        e.put_u32(extras.retained_exporter_secrets.len() as u32);
        for (&epoch, sec) in &extras.retained_exporter_secrets {
            e.put_u64(epoch);
            e.put_opaque_varint(sec);
        }
    });
    w.into_bytes()
}

pub fn decode_state_envelope(bytes: &[u8]) -> Result<(Vec<u8>, ClientStateExtras), GroupError> {
    let mut r = TlsReader::new(bytes);
    let ver = r.read_u16()?;
    if ver != 1 {
        return Err(GroupError::Invalid(format!(
            "unsupported StateEnvelope version {ver}"
        )));
    }
    let ts_state = r.read_opaque_varint()?;
    let e_bytes = r.read_opaque_varint()?;
    let mut er = TlsReader::new(&e_bytes);
    let joiner_secret = er.read_opaque_varint()?;
    let welcome_secret = er.read_opaque_varint()?;
    let epoch_secret = er.read_opaque_varint()?;
    let removed = er.read_u8()? == 1;
    let n = er.read_u32()? as usize;
    let mut retained_exporter_secrets = BTreeMap::new();
    for _ in 0..n {
        let ep = er.read_u64()?;
        let sec = er.read_opaque_varint()?;
        retained_exporter_secrets.insert(ep, sec);
    }
    Ok((
        ts_state,
        ClientStateExtras {
            joiner_secret,
            welcome_secret,
            epoch_secret,
            removed,
            retained_exporter_secrets,
        },
    ))
}

// --- High-level CordnMls / CordnGroup ---

pub fn cordn_known_extensions() -> HashSet<u16> {
    [
        GROUP_METADATA_EXTENSION_TYPE,
        APP_DATA_DICTIONARY_EXTENSION_TYPE,
    ]
    .into_iter()
    .collect()
}

#[derive(Clone, Debug)]
pub enum ProcessOutcome {
    Application {
        sender_leaf_index: u32,
        sender_identity_hex: String,
        authenticated_data: Vec<u8>,
        payload: Vec<u8>,
        former_epoch: bool,
    },
    CommitApplied {
        sender_leaf_index: u32,
        sender_identity_hex: Option<String>,
        proposals: Vec<ProposalSummary>,
        members_before: Vec<(u32, String)>,
        new_epoch: u64,
        removed_self: bool,
    },
    ProposalStored {
        sender_leaf_index: u32,
    },
    Rejected {
        reason: String,
        sender_leaf_index: u32,
    },
    /// A message from this device's own leaf at a key number it had used
    /// already: another device of the account sent it, at the same place in
    /// the leaf's ratchet as this one did (Cordn multi-device 10.1). It
    /// cannot be opened here, and it is no sign this device is behind.
    SiblingSend {
        generation: u32,
    },
    Failed(String),
}

pub fn generate_cordn_key_package(
    identity_hex: &str,
    last_resort: bool,
) -> Result<GeneratedKeyPackage, GroupError> {
    let id = normalize_identity(identity_hex)?;
    let exts = if last_resort {
        vec![last_resort_extension()]
    } else {
        Vec::new()
    };
    let bundle =
        MlsGroup::generate_key_package(id.into_bytes(), Capabilities::cordn_default(), exts, None)?;
    let kp_bytes = bundle.key_package.to_tls_bytes();
    let kp_ref_hex = hex::encode(bundle.key_package.reference());
    let bundle_bytes = encode_key_package_bundle(&bundle)?;
    Ok(GeneratedKeyPackage {
        kp_bytes,
        kp_ref_hex,
        bundle_bytes,
        is_last_resort: bundle.key_package.is_last_resort(),
    })
}

pub fn generate_cordn_key_package_with_proof(
    keys: &crate::nostr::keys::NostrKeys,
    last_resort: bool,
) -> Result<GeneratedKeyPackage, GroupError> {
    let id = normalize_identity(keys.public_key_hex())?;
    let exts = if last_resort {
        vec![last_resort_extension()]
    } else {
        Vec::new()
    };
    let bundle = MlsGroup::generate_key_package_with_proof(
        id.into_bytes(),
        Capabilities::cordn_default(),
        exts,
        None,
        Some(keys),
    )?;
    let kp_bytes = bundle.key_package.to_tls_bytes();
    let kp_ref_hex = hex::encode(bundle.key_package.reference());
    let bundle_bytes = encode_key_package_bundle(&bundle)?;
    Ok(GeneratedKeyPackage {
        kp_bytes,
        kp_ref_hex,
        bundle_bytes,
        is_last_resort: bundle.key_package.is_last_resort(),
    })
}

pub fn inspect_key_package(kp_bytes: &[u8]) -> Result<KeyPackageInfo, GroupError> {
    let mut r = TlsReader::new(kp_bytes);
    let kp = MlsKeyPackage::decode_tls(&mut r)?;
    if r.has_remaining() {
        return Err(GroupError::Invalid("trailing bytes in KeyPackage".into()));
    }
    if !kp.verify_signature() {
        return Err(GroupError::Invalid("Invalid KeyPackage signature".into()));
    }
    let identity_hex = kp.leaf_node.credential.identity_hex().ok_or_else(|| {
        GroupError::Invalid("KeyPackage lacks BasicCredential hex identity".into())
    })?;
    Ok(KeyPackageInfo {
        identity_hex,
        kp_ref_hex: hex::encode(kp.reference()),
        is_last_resort: kp.is_last_resort(),
        cipher_suite: kp.cipher_suite,
        advertised_extensions: kp.leaf_node.capabilities.extensions.clone(),
        not_before: kp.leaf_node.lifetime.map(|l| l.not_before),
        not_after: kp.leaf_node.lifetime.map(|l| l.not_after),
    })
}

fn normalize_identity(hex_str: &str) -> Result<String, GroupError> {
    let n = hex_str.trim().to_ascii_lowercase();
    if n.len() != 64 || !n.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(GroupError::Invalid(format!(
            "Invalid identity pubkey: {hex_str}"
        )));
    }
    Ok(n)
}

pub fn check_admin_policy(
    metadata: Option<&GroupMetadata>,
    sender_identity: Option<&str>,
    proposals: &[ProposalSummary],
) -> bool {
    let privileged = proposals.iter().any(|p| {
        matches!(
            p,
            ProposalSummary::Add { .. }
                | ProposalSummary::Remove { .. }
                | ProposalSummary::GroupContextExtensions { .. }
        )
    });
    if !privileged {
        return true;
    }
    let Some(sid) = sender_identity else {
        return false;
    };
    metadata.is_none_or(|m| m.is_admin(sid))
}

/// What an invitation says about its group before it is accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WelcomePreview {
    pub gid: String,
    /// The group's name, when it has one.
    pub name: Option<String>,
    /// The member who made the welcome, as their leaf names them. As with
    /// every member, the name is what the leaf says: MLS ties the welcome to
    /// the leaf's key, and nothing ties that key to the Nostr one.
    pub inviter: Option<String>,
    /// How many members the group has, the invited one included.
    pub member_count: usize,
}

#[derive(Clone)]
pub struct CordnGroup {
    pub inner: MlsGroup,
    pub removed_flag: bool,
}

impl CordnGroup {
    pub fn create(
        gid: &str,
        identity_hex: &str,
        metadata: Option<&GroupMetadata>,
    ) -> Result<Self, GroupError> {
        let id = normalize_identity(identity_hex)?;
        let exts = match metadata {
            Some(m) => vec![m.to_extension().map_err(GroupError::Invalid)?],
            None => Vec::new(),
        };
        let inner = MlsGroup::create(
            id.into_bytes(),
            gid.as_bytes().to_vec(),
            exts,
            Capabilities::cordn_default(),
            cordn_known_extensions(),
        )?;
        Ok(Self {
            inner,
            removed_flag: false,
        })
    }

    pub fn create_with_proof(
        gid: &str,
        keys: &crate::nostr::keys::NostrKeys,
        metadata: Option<&GroupMetadata>,
    ) -> Result<Self, GroupError> {
        let id = normalize_identity(keys.public_key_hex())?;
        let exts = match metadata {
            Some(m) => vec![m.to_extension().map_err(GroupError::Invalid)?],
            None => Vec::new(),
        };
        let inner = MlsGroup::create_with_proof(
            id.into_bytes(),
            gid.as_bytes().to_vec(),
            exts,
            Capabilities::cordn_default(),
            cordn_known_extensions(),
            Some(keys),
        )?;
        Ok(Self {
            inner,
            removed_flag: false,
        })
    }

    pub fn join_from_welcome(
        welcome_bytes: &[u8],
        kp_bytes: &[u8],
        bundle_bytes: &[u8],
    ) -> Result<Self, GroupError> {
        let bundle = decode_key_package_bundle(kp_bytes, bundle_bytes)?;
        let inner =
            MlsGroup::process_welcome(welcome_bytes, &bundle, None, cordn_known_extensions())?;
        Ok(Self {
            inner,
            removed_flag: false,
        })
    }

    /// What a welcome says about its group, read without joining it. The
    /// welcome is opened and checked as a join would, nothing is kept and
    /// nothing is sent, so the key package stays good for the join itself.
    pub fn preview_welcome(
        welcome_bytes: &[u8],
        kp_bytes: &[u8],
        bundle_bytes: &[u8],
    ) -> Result<WelcomePreview, GroupError> {
        let bundle = decode_key_package_bundle(kp_bytes, bundle_bytes)?;
        let (inner, signer) =
            MlsGroup::process_welcome_from(welcome_bytes, &bundle, None, cordn_known_extensions())?;
        let inviter = inner.member_identity_hex(signer);
        let group = Self {
            inner,
            removed_flag: false,
        };
        Ok(WelcomePreview {
            gid: group.gid(),
            name: group
                .metadata()
                .map(|m| m.name.trim().to_owned())
                .filter(|name| !name.is_empty()),
            inviter,
            member_count: group.members().len(),
        })
    }

    pub fn from_ts_mls_client_state(
        bytes: &[u8],
        retained_exporters: &BTreeMap<u64, Vec<u8>>,
    ) -> Result<Self, GroupError> {
        let mut extras = ClientStateExtras::default();
        extras.retained_exporter_secrets = retained_exporters.clone();
        let (state, removed) = import_ts_mls_client_state(bytes, &extras)?;
        let inner = MlsGroup::restore(state, cordn_known_extensions())?;
        Ok(Self {
            inner,
            removed_flag: removed,
        })
    }

    pub fn restore_snapshot(snapshot: &[u8]) -> Result<Self, GroupError> {
        let (ts_state, extras) = decode_state_envelope(snapshot)?;
        let ts_state = zeroize::Zeroizing::new(ts_state);
        let (state, removed) = import_ts_mls_client_state(&ts_state, &extras)?;
        let inner = MlsGroup::restore(state, cordn_known_extensions())?;
        Ok(Self {
            inner,
            removed_flag: removed,
        })
    }

    pub fn snapshot(&self) -> Result<Vec<u8>, GroupError> {
        let mut st = self.inner.save_state();
        let removed = self.removed_flag || !self.inner.is_local_member();
        let ts_bytes = zeroize::Zeroizing::new(export_ts_mls_client_state(&st, removed)?);
        let mut retained_exporters = BTreeMap::new();
        for r in &st.retained_epochs {
            if !r.exporter_secret.is_empty() {
                retained_exporters.insert(r.epoch, r.exporter_secret.clone());
            }
        }
        let extras = ClientStateExtras {
            joiner_secret: std::mem::take(&mut st.epoch_secrets.joiner_secret),
            welcome_secret: std::mem::take(&mut st.epoch_secrets.welcome_secret),
            epoch_secret: std::mem::take(&mut st.epoch_secrets.epoch_secret),
            removed,
            retained_exporter_secrets: retained_exporters,
        };
        Ok(encode_state_envelope(&ts_bytes, &extras))
    }

    pub fn ts_mls_client_state(&self) -> Result<Vec<u8>, GroupError> {
        let st = self.inner.save_state();
        let removed = self.removed_flag || !self.inner.is_local_member();
        export_ts_mls_client_state(&st, removed)
    }

    pub fn gid(&self) -> String {
        String::from_utf8_lossy(self.inner.group_id()).into_owned()
    }

    pub fn epoch(&self) -> u64 {
        self.inner.epoch()
    }

    pub fn own_leaf_index(&self) -> u32 {
        self.inner.my_leaf_index
    }

    /// The epoch fingerprint of this state (Cordn multi-device 10): its
    /// epoch, tree hash and confirmed transcript hash, as the group context
    /// holds them. Two states with the same one are the same state; two at
    /// one epoch with different ones came from two commits on one epoch.
    pub fn epoch_fingerprint(&self) -> String {
        let context = &self.inner.group_context;
        format!(
            "{}:{}:{}",
            context.epoch,
            hex::encode(&context.tree_hash),
            hex::encode(&context.confirmed_transcript_hash)
        )
    }

    /// Whose leaf this state holds: the identity at its own leaf.
    pub fn own_identity_hex(&self) -> Option<String> {
        self.inner.member_identity_hex(self.inner.my_leaf_index)
    }

    /// The exporter secrets of this epoch and of those kept before it: what
    /// a state that takes this one's place keeps, so a message a late
    /// sender sealed under the epoch left still opens (Cordn multi-device
    /// 14, envelope retention parity).
    pub fn exporter_secrets_to_hand_on(&self) -> BTreeMap<u64, Vec<u8>> {
        let mut out = self.inner.former_exporter_secrets();
        out.insert(
            self.inner.epoch(),
            self.inner.epoch_secrets.exporter_secret.clone(),
        );
        out
    }

    pub fn members(&self) -> Vec<(u32, String)> {
        self.inner
            .members()
            .into_iter()
            .filter_map(|(leaf, ln)| ln.credential.identity_hex().map(|id| (leaf, id)))
            .collect()
    }

    pub fn other_member(&self, own_pk: &str) -> Option<String> {
        let members = self.members();
        if members.len() == 2 {
            members
                .into_iter()
                .map(|(_, id)| id)
                .find(|id| !id.eq_ignore_ascii_case(own_pk))
        } else {
            None
        }
    }

    pub fn metadata(&self) -> Option<GroupMetadata> {
        self.read_metadata().and_then(Result::ok)
    }

    /// The group's metadata extension: `None` when the group has none, and
    /// an error when it has one this build cannot read.
    pub fn read_metadata(&self) -> Option<Result<GroupMetadata, String>> {
        self.inner
            .extensions()
            .iter()
            .find(|e| e.extension_type == GROUP_METADATA_EXTENSION_TYPE)
            .map(|e| GroupMetadata::decode(&e.extension_data))
    }

    /// The metadata an edit of the group's name or description starts from.
    /// A group without the extension is one whose members are all equal
    /// (Cordn spec/01), and stays so. One whose extension cannot be read is
    /// not edited at all: writing a fresh one in its place would drop its
    /// admins and everything else it holds.
    pub fn editable_metadata(&self) -> Result<GroupMetadata, GroupError> {
        match self.read_metadata() {
            Some(Ok(metadata)) => Ok(metadata),
            Some(Err(reason)) => Err(GroupError::Invalid(format!(
                "this group's settings cannot be read by this version, so they are left as they are ({reason})"
            ))),
            None => Ok(GroupMetadata::default()),
        }
    }

    pub fn is_admin(&self, pk_hex: &str) -> bool {
        self.metadata().is_none_or(|m| m.is_admin(pk_hex))
    }

    /// Checks whether the member leaf at `leaf_index` carries a valid account identity proof (`0x8009`).
    pub fn is_leaf_confirmed(&self, leaf_index: u32) -> bool {
        self.inner.is_leaf_confirmed(leaf_index)
    }

    /// Returns true if the account has at least one leaf in the current tree
    /// and EVERY leaf for that account is confirmed with a valid `0x8009` proof.
    pub fn is_account_confirmed(&self, account_hex: &str) -> bool {
        self.inner.is_account_confirmed(account_hex)
    }

    /// Returns the set of all confirmed account hex strings in the group.
    pub fn confirmed_accounts(&self) -> HashSet<String> {
        self.inner.confirmed_accounts()
    }

    pub fn exporter_group_payload(&self) -> Result<Vec<u8>, GroupError> {
        self.inner
            .exporter_secret(EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD, 32)
    }

    pub fn exporter_encrypted_media(&self) -> Result<[u8; 32], GroupError> {
        let v =
            self.inner
                .exporter_secret(EXPORTER_LABEL_CORDN, EXPORTER_CTX_ENCRYPTED_MEDIA, 32)?;
        v.try_into()
            .map_err(|_| GroupError::Invalid("encrypted-media exporter was not 32 bytes".into()))
    }

    pub fn exporter_call_key(&self) -> Result<[u8; 32], GroupError> {
        let v = self
            .inner
            .exporter_secret(EXPORTER_LABEL_CORDN, EXPORTER_CTX_E2EE_CALL, 32)?;
        v.try_into()
            .map_err(|_| GroupError::Invalid("e2ee-call exporter was not 32 bytes".into()))
    }

    pub fn former_group_payload_keys(&self) -> Vec<(u64, Vec<u8>)> {
        self.inner
            .former_exporter_secrets()
            .into_iter()
            .rev()
            .filter_map(|(ep, exp_sec)| {
                schedule::mls_exporter(
                    &exp_sec,
                    EXPORTER_LABEL_CORDN,
                    EXPORTER_CTX_GROUP_PAYLOAD,
                    32,
                )
                .ok()
                .map(|k| (ep, k))
            })
            .collect()
    }

    pub fn encrypt_application(
        &mut self,
        payload: &[u8],
        auth_data: &[u8],
    ) -> Result<Vec<u8>, GroupError> {
        self.inner.encrypt(payload, auth_data)
    }

    /// Refuses a change that only an admin may make when this member is not
    /// one. Every other member refuses such a commit, the coordinator cannot
    /// tell and stores it all the same, and so the member who made it would
    /// go on alone in an epoch nobody else is in, read by no one.
    fn require_admin(&self) -> Result<(), GroupError> {
        let own = self.inner.member_identity_hex(self.inner.my_leaf_index);
        if own.is_some_and(|own| self.is_admin(&own)) {
            Ok(())
        } else {
            Err(GroupError::Invalid(
                "only an admin of this group can add or remove members or change its settings"
                    .into(),
            ))
        }
    }

    pub fn commit_add_members(&mut self, kps: &[&[u8]]) -> Result<CommitResult, GroupError> {
        self.require_admin()?;
        for kp in kps {
            self.inner.propose_add(kp)?;
        }
        self.inner
            .commit(Some((EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD)))
    }

    pub fn commit_remove_member(&mut self, leaf_index: u32) -> Result<CommitResult, GroupError> {
        self.commit_remove_members(&[leaf_index])
    }

    pub fn commit_remove_members(
        &mut self,
        leaf_indices: &[u32],
    ) -> Result<CommitResult, GroupError> {
        self.require_admin()?;
        let mut target_pks = HashSet::new();
        for &leaf in leaf_indices {
            if let Some(pk) = self.inner.member_identity_hex(leaf) {
                target_pks.insert(pk.trim().to_ascii_lowercase());
            }
        }
        if let Some(mut meta) = self.metadata() {
            let initial_len = meta.admin_pubkeys.len();
            meta.admin_pubkeys
                .retain(|a| !target_pks.contains(&a.trim().to_ascii_lowercase()));
            if meta.admin_pubkeys.len() != initial_len {
                let mut kept: Vec<Extension> = self
                    .inner
                    .extensions()
                    .iter()
                    .filter(|e| e.extension_type != GROUP_METADATA_EXTENSION_TYPE)
                    .cloned()
                    .collect();
                kept.push(meta.to_extension().map_err(GroupError::Invalid)?);
                self.inner.propose_group_context_extensions(kept);
            }
        }
        for &leaf in leaf_indices {
            self.inner.propose_remove(leaf)?;
        }
        self.inner
            .commit(Some((EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD)))
    }

    pub fn commit_replace_members(
        &mut self,
        remove_leaves: &[u32],
        kps: &[&[u8]],
    ) -> Result<CommitResult, GroupError> {
        self.require_admin()?;
        let mut seen = HashSet::new();
        for &l in remove_leaves {
            if seen.insert(l) {
                self.inner.propose_remove(l)?;
            }
        }
        for kp in kps {
            self.inner.propose_add(kp)?;
        }
        self.inner
            .commit(Some((EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD)))
    }

    pub fn commit_self_update(&mut self) -> Result<CommitResult, GroupError> {
        self.inner
            .commit(Some((EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD)))
    }

    pub fn commit_metadata(
        &mut self,
        metadata: &GroupMetadata,
    ) -> Result<CommitResult, GroupError> {
        self.require_admin()?;
        let mut kept: Vec<Extension> = self
            .inner
            .extensions()
            .iter()
            .filter(|e| e.extension_type != GROUP_METADATA_EXTENSION_TYPE)
            .cloned()
            .collect();
        kept.push(metadata.to_extension().map_err(GroupError::Invalid)?);
        self.inner.propose_group_context_extensions(kept);
        self.inner
            .commit(Some((EXPORTER_LABEL_CORDN, EXPORTER_CTX_GROUP_PAYLOAD)))
    }

    /// The epoch and kind a framed MLS message states for itself, before
    /// anything about it is checked; `None` when it is not one.
    pub fn message_header(mls_bytes: &[u8]) -> Option<(u64, crate::mls::framing::ContentType)> {
        use crate::mls::framing::{MlsMessage, PrivateMessage, PublicMessage, WireFormat};
        let message = MlsMessage::decode_tls(&mut TlsReader::new(mls_bytes)).ok()?;
        let mut payload = TlsReader::new(&message.payload);
        match message.wire_format {
            WireFormat::PrivateMessage => {
                let private = PrivateMessage::decode_tls(&mut payload).ok()?;
                Some((private.epoch, private.content_type))
            }
            WireFormat::PublicMessage => {
                let public = PublicMessage::decode_tls(&mut payload).ok()?;
                Some((public.epoch, public.content_type))
            }
            _ => None,
        }
    }

    pub fn process(&mut self, mls_bytes: &[u8]) -> ProcessOutcome {
        self.process_with_admin_policy(mls_bytes)
    }

    pub fn process_with_admin_policy(&mut self, mls_bytes: &[u8]) -> ProcessOutcome {
        let meta = self.metadata();
        let own_leaf = self.inner.my_leaf_index;
        let members_before = self.members();
        let gate = |sender_leaf: u32, sender_id: Option<&str>, props: &[ProposalSummary]| -> bool {
            sender_leaf != own_leaf && check_admin_policy(meta.as_ref(), sender_id, props)
        };
        match self.inner.process(mls_bytes, Some(&gate)) {
            Ok(dec) => match dec.content_type {
                crate::mls::framing::ContentType::Application => ProcessOutcome::Application {
                    sender_leaf_index: dec.sender_leaf_index,
                    sender_identity_hex: self
                        .inner
                        .member_identity_hex(dec.sender_leaf_index)
                        .unwrap_or_default(),
                    authenticated_data: dec.authenticated_data,
                    payload: dec.content,
                    former_epoch: dec.former_epoch,
                },
                crate::mls::framing::ContentType::Commit => {
                    if dec.removed_self {
                        self.removed_flag = true;
                    }
                    let sender_identity_hex = members_before
                        .iter()
                        .find(|(l, _)| *l == dec.sender_leaf_index)
                        .map(|(_, id)| id.clone());
                    ProcessOutcome::CommitApplied {
                        sender_leaf_index: dec.sender_leaf_index,
                        sender_identity_hex,
                        proposals: dec.commit_proposals,
                        members_before,
                        new_epoch: dec.new_epoch,
                        removed_self: dec.removed_self,
                    }
                }
                crate::mls::framing::ContentType::Proposal => ProcessOutcome::ProposalStored {
                    sender_leaf_index: dec.sender_leaf_index,
                },
            },
            Err(GroupError::PolicyRejected { sender_leaf, .. }) => ProcessOutcome::Rejected {
                reason: if sender_leaf == own_leaf {
                    "SiblingCommit".into()
                } else {
                    "Unauthorized".into()
                },
                sender_leaf_index: sender_leaf,
            },
            Err(GroupError::StaleGeneration {
                leaf_index,
                generation,
            }) if leaf_index == own_leaf => ProcessOutcome::SiblingSend { generation },
            Err(e) => ProcessOutcome::Failed(e.to_string()),
        }
    }
}
