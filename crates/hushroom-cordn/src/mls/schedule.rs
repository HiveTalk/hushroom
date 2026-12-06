//! MLS Key Schedule & Secret Tree (RFC 9420 §8, §9).

use crate::mls::crypto::{self, MlsCryptoError};
use crate::mls::extensions::Extension;
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use crate::mls::tree_math;
use crate::mls::wipe;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;

const MAX_RATCHET_STEPS_PER_CALL: u32 = 4096;
const MAX_SKIPPED_KEYS: usize = 1000;
const MAX_CONSUMED_PER_SENDER: usize = 1000;

#[derive(Debug, Error)]
pub enum ScheduleError {
    #[error("crypto error: {0}")]
    Crypto(#[from] MlsCryptoError),
    #[error(
        "stale or replayed generation {generation} for leaf {leaf_index} (current={current:?})"
    )]
    StaleGeneration {
        leaf_index: u32,
        generation: u32,
        current: Option<u32>,
    },
    #[error("ratchet generation jump too large for leaf {leaf_index}: {steps} steps")]
    JumpTooLarge { leaf_index: u32, steps: u32 },
    #[error("no secret-tree node secret left to derive leaf {0}")]
    MissingNodeSecret(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupContext {
    pub version: u16,
    pub cipher_suite: u16,
    pub group_id: Vec<u8>,
    pub epoch: u64,
    pub tree_hash: Vec<u8>,
    pub confirmed_transcript_hash: Vec<u8>,
    pub extensions: Vec<Extension>,
}

impl TlsEncode for GroupContext {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.version);
        w.put_u16(self.cipher_suite);
        w.put_opaque_varint(&self.group_id);
        w.put_u64(self.epoch);
        w.put_opaque_varint(&self.tree_hash);
        w.put_opaque_varint(&self.confirmed_transcript_hash);
        w.put_vector_varint(&self.extensions);
    }
}

impl GroupContext {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            version: r.read_u16()?,
            cipher_suite: r.read_u16()?,
            group_id: r.read_opaque_varint()?,
            epoch: r.read_u64()?,
            tree_hash: r.read_opaque_varint()?,
            confirmed_transcript_hash: r.read_opaque_varint()?,
            extensions: r.read_vector_varint(Extension::decode_tls)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpochSecrets {
    pub joiner_secret: Vec<u8>,
    pub welcome_secret: Vec<u8>,
    pub epoch_secret: Vec<u8>,
    pub sender_data_secret: Vec<u8>,
    pub encryption_secret: Vec<u8>,
    pub exporter_secret: Vec<u8>,
    pub epoch_authenticator: Vec<u8>,
    pub external_secret: Vec<u8>,
    pub confirmation_key: Vec<u8>,
    pub membership_key: Vec<u8>,
    pub resumption_psk: Vec<u8>,
    pub init_secret: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(EpochSecrets {
    joiner_secret,
    welcome_secret,
    epoch_secret,
    sender_data_secret,
    encryption_secret,
    exporter_secret,
    epoch_authenticator,
    external_secret,
    confirmation_key,
    membership_key,
    resumption_psk,
    init_secret,
});

pub fn derive_epoch_secrets(
    group_context_bytes: &[u8],
    commit_secret: &[u8],
    init_secret: &[u8],
    psk_secret: &[u8],
) -> Result<EpochSecrets, MlsCryptoError> {
    let prk = zeroize::Zeroizing::new(crypto::hkdf_extract(init_secret, commit_secret));
    let joiner_secret =
        crypto::expand_with_label(&prk, "joiner", group_context_bytes, crypto::HASH_LEN)?;
    let member_secret = zeroize::Zeroizing::new(crypto::hkdf_extract(&joiner_secret, psk_secret));
    let welcome_secret = crypto::derive_secret(&member_secret, "welcome")?;
    let epoch_secret = crypto::expand_with_label(
        &member_secret,
        "epoch",
        group_context_bytes,
        crypto::HASH_LEN,
    )?;

    Ok(EpochSecrets {
        joiner_secret,
        welcome_secret,
        sender_data_secret: crypto::derive_secret(&epoch_secret, "sender data")?,
        encryption_secret: crypto::derive_secret(&epoch_secret, "encryption")?,
        exporter_secret: crypto::derive_secret(&epoch_secret, "exporter")?,
        epoch_authenticator: crypto::derive_secret(&epoch_secret, "authentication")?,
        external_secret: crypto::derive_secret(&epoch_secret, "external")?,
        confirmation_key: crypto::derive_secret(&epoch_secret, "confirm")?,
        membership_key: crypto::derive_secret(&epoch_secret, "membership")?,
        resumption_psk: crypto::derive_secret(&epoch_secret, "resumption")?,
        init_secret: crypto::derive_secret(&epoch_secret, "init")?,
        epoch_secret,
    })
}

pub fn epoch_secrets_from_member_secret(
    group_context_bytes: &[u8],
    joiner_secret: Vec<u8>,
    welcome_secret: Vec<u8>,
    member_secret: &[u8],
) -> Result<EpochSecrets, MlsCryptoError> {
    let epoch_secret = crypto::expand_with_label(
        member_secret,
        "epoch",
        group_context_bytes,
        crypto::HASH_LEN,
    )?;
    Ok(EpochSecrets {
        joiner_secret,
        welcome_secret,
        sender_data_secret: crypto::derive_secret(&epoch_secret, "sender data")?,
        encryption_secret: crypto::derive_secret(&epoch_secret, "encryption")?,
        exporter_secret: crypto::derive_secret(&epoch_secret, "exporter")?,
        epoch_authenticator: crypto::derive_secret(&epoch_secret, "authentication")?,
        external_secret: crypto::derive_secret(&epoch_secret, "external")?,
        confirmation_key: crypto::derive_secret(&epoch_secret, "confirm")?,
        membership_key: crypto::derive_secret(&epoch_secret, "membership")?,
        resumption_psk: crypto::derive_secret(&epoch_secret, "resumption")?,
        init_secret: crypto::derive_secret(&epoch_secret, "init")?,
        epoch_secret,
    })
}

pub fn mls_exporter(
    exporter_secret: &[u8],
    label: &str,
    context: &[u8],
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    let derived = zeroize::Zeroizing::new(crypto::expand_with_label(
        exporter_secret,
        label,
        &[],
        crypto::HASH_LEN,
    )?);
    let ctx_hash = crypto::sha256(context);
    crypto::expand_with_label(&derived, "exported", &ctx_hash, length)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SenderRatchetState {
    pub handshake_secret: Vec<u8>,
    pub handshake_generation: u32,
    pub application_secret: Vec<u8>,
    pub application_generation: u32,
}

crate::mls::wipe::wipe_on_drop!(SenderRatchetState {
    handshake_secret,
    application_secret
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyNonceGeneration {
    pub key: Vec<u8>,
    pub nonce: Vec<u8>,
    pub generation: u32,
}

crate::mls::wipe::wipe_on_drop!(KeyNonceGeneration { key, nonce });

#[derive(Clone, Debug)]
pub struct SecretTree {
    pub leaf_count: usize,
    node_secrets: BTreeMap<usize, Vec<u8>>,
    sender_state: BTreeMap<u32, SenderRatchetState>,
    skipped_app: BTreeMap<(u32, u32), Vec<u8>>,
    skipped_hs: BTreeMap<(u32, u32), Vec<u8>>,
    consumed_app: HashMap<u32, BTreeSet<u32>>,
    consumed_hs: HashMap<u32, BTreeSet<u32>>,
}

crate::mls::wipe::wipe_on_drop!(SecretTree {
    node_secrets,
    skipped_app,
    skipped_hs
});

impl SecretTree {
    pub fn new(encryption_secret: &[u8], leaf_count: usize) -> Self {
        let mut node_secrets = BTreeMap::new();
        if !encryption_secret.is_empty() && leaf_count > 0 {
            node_secrets.insert(tree_math::root(leaf_count), encryption_secret.to_vec());
        }
        Self {
            leaf_count,
            node_secrets,
            sender_state: BTreeMap::new(),
            skipped_app: BTreeMap::new(),
            skipped_hs: BTreeMap::new(),
            consumed_app: HashMap::new(),
            consumed_hs: HashMap::new(),
        }
    }

    pub fn node_secrets(&self) -> &BTreeMap<usize, Vec<u8>> {
        &self.node_secrets
    }

    pub fn sender_states(&self) -> &BTreeMap<u32, SenderRatchetState> {
        &self.sender_state
    }

    pub fn skipped_app(&self) -> &BTreeMap<(u32, u32), Vec<u8>> {
        &self.skipped_app
    }

    pub fn skipped_hs(&self) -> &BTreeMap<(u32, u32), Vec<u8>> {
        &self.skipped_hs
    }

    pub fn import_state(
        &mut self,
        node_secrets: BTreeMap<usize, Vec<u8>>,
        senders: BTreeMap<u32, SenderRatchetState>,
        skipped_app: BTreeMap<(u32, u32), Vec<u8>>,
        skipped_hs: BTreeMap<(u32, u32), Vec<u8>>,
    ) {
        if !node_secrets.is_empty() {
            wipe::clear(&mut self.node_secrets);
            self.node_secrets = node_secrets;
        }
        self.sender_state.extend(senders);
        for (k, v) in skipped_app {
            if self.skipped_app.len() < MAX_SKIPPED_KEYS {
                wipe::insert(&mut self.skipped_app, k, v);
            }
        }
        for (k, v) in skipped_hs {
            if self.skipped_hs.len() < MAX_SKIPPED_KEYS {
                wipe::insert(&mut self.skipped_hs, k, v);
            }
        }
    }

    pub fn next_application_key_nonce(
        &mut self,
        leaf_index: u32,
    ) -> Result<KeyNonceGeneration, ScheduleError> {
        let st = self.get_or_init_sender(leaf_index)?;
        let res = derive_key_nonce(&st.application_secret, st.application_generation)?;
        let next_secret = crypto::derive_tree_secret(
            &st.application_secret,
            "secret",
            st.application_generation,
            crypto::HASH_LEN,
        )?;
        let cur_gen = st.application_generation;
        if let Some(entry) = self.sender_state.get_mut(&leaf_index) {
            wipe::replace(&mut entry.application_secret, next_secret);
            entry.application_generation = cur_gen + 1;
        }
        Ok(res)
    }

    pub fn next_handshake_key_nonce(
        &mut self,
        leaf_index: u32,
    ) -> Result<KeyNonceGeneration, ScheduleError> {
        let st = self.get_or_init_sender(leaf_index)?;
        let res = derive_key_nonce(&st.handshake_secret, st.handshake_generation)?;
        let next_secret = crypto::derive_tree_secret(
            &st.handshake_secret,
            "secret",
            st.handshake_generation,
            crypto::HASH_LEN,
        )?;
        let cur_gen = st.handshake_generation;
        if let Some(entry) = self.sender_state.get_mut(&leaf_index) {
            wipe::replace(&mut entry.handshake_secret, next_secret);
            entry.handshake_generation = cur_gen + 1;
        }
        Ok(res)
    }

    pub fn application_key_nonce_for_generation(
        &mut self,
        leaf_index: u32,
        generation: u32,
    ) -> Result<KeyNonceGeneration, ScheduleError> {
        Self::advance_or_consume(
            &mut self.sender_state,
            &mut self.skipped_app,
            &mut self.consumed_app,
            &mut self.node_secrets,
            self.leaf_count,
            leaf_index,
            generation,
            true,
        )
    }

    pub fn handshake_key_nonce_for_generation(
        &mut self,
        leaf_index: u32,
        generation: u32,
    ) -> Result<KeyNonceGeneration, ScheduleError> {
        Self::advance_or_consume(
            &mut self.sender_state,
            &mut self.skipped_hs,
            &mut self.consumed_hs,
            &mut self.node_secrets,
            self.leaf_count,
            leaf_index,
            generation,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_or_consume(
        sender_state: &mut BTreeMap<u32, SenderRatchetState>,
        skipped: &mut BTreeMap<(u32, u32), Vec<u8>>,
        consumed: &mut HashMap<u32, BTreeSet<u32>>,
        node_secrets: &mut BTreeMap<usize, Vec<u8>>,
        leaf_count: usize,
        leaf_index: u32,
        generation: u32,
        is_app: bool,
    ) -> Result<KeyNonceGeneration, ScheduleError> {
        if let Some(cached_secret) = skipped.remove(&(leaf_index, generation)) {
            let cached_secret = zeroize::Zeroizing::new(cached_secret);
            let set = consumed.entry(leaf_index).or_default();
            if !set.insert(generation) {
                return Err(ScheduleError::StaleGeneration {
                    leaf_index,
                    generation,
                    current: None,
                });
            }
            return Ok(derive_key_nonce(&cached_secret, generation)?);
        }

        if let std::collections::btree_map::Entry::Vacant(e) = sender_state.entry(leaf_index) {
            let leaf_secret =
                zeroize::Zeroizing::new(get_leaf_secret(node_secrets, leaf_count, leaf_index)?);
            let hs = crypto::expand_with_label(&leaf_secret, "handshake", &[], crypto::HASH_LEN)?;
            let app =
                crypto::expand_with_label(&leaf_secret, "application", &[], crypto::HASH_LEN)?;
            e.insert(SenderRatchetState {
                handshake_secret: hs,
                handshake_generation: 0,
                application_secret: app,
                application_generation: 0,
            });
        }

        let st = sender_state.get(&leaf_index).unwrap().clone();
        let (cur_gen, cur_secret) = if is_app {
            (
                st.application_generation,
                zeroize::Zeroizing::new(st.application_secret.clone()),
            )
        } else {
            (
                st.handshake_generation,
                zeroize::Zeroizing::new(st.handshake_secret.clone()),
            )
        };

        if generation < cur_gen {
            return Err(ScheduleError::StaleGeneration {
                leaf_index,
                generation,
                current: Some(cur_gen),
            });
        }
        let steps = generation - cur_gen;
        if steps > MAX_RATCHET_STEPS_PER_CALL {
            return Err(ScheduleError::JumpTooLarge { leaf_index, steps });
        }

        let set = consumed.entry(leaf_index).or_default();
        if !set.insert(generation) {
            return Err(ScheduleError::StaleGeneration {
                leaf_index,
                generation,
                current: None,
            });
        }
        if set.len() > MAX_CONSUMED_PER_SENDER {
            set.retain(|&g| g >= cur_gen);
        }

        let mut secret = cur_secret;
        let mut g = cur_gen;
        while g < generation {
            if skipped.len() < MAX_SKIPPED_KEYS {
                wipe::insert(skipped, (leaf_index, g), secret.to_vec());
            }
            secret = zeroize::Zeroizing::new(crypto::derive_tree_secret(
                &secret,
                "secret",
                g,
                crypto::HASH_LEN,
            )?);
            g += 1;
        }

        let res = derive_key_nonce(&secret, generation)?;
        let next_secret =
            crypto::derive_tree_secret(&secret, "secret", generation, crypto::HASH_LEN)?;
        let entry = sender_state.get_mut(&leaf_index).unwrap();
        if is_app {
            wipe::replace(&mut entry.application_secret, next_secret);
            entry.application_generation = generation + 1;
        } else {
            wipe::replace(&mut entry.handshake_secret, next_secret);
            entry.handshake_generation = generation + 1;
        }
        Ok(res)
    }

    fn get_or_init_sender(&mut self, leaf_index: u32) -> Result<SenderRatchetState, ScheduleError> {
        if let Some(st) = self.sender_state.get(&leaf_index) {
            return Ok(st.clone());
        }
        let leaf_secret = zeroize::Zeroizing::new(get_leaf_secret(
            &mut self.node_secrets,
            self.leaf_count,
            leaf_index,
        )?);
        let hs = crypto::expand_with_label(&leaf_secret, "handshake", &[], crypto::HASH_LEN)?;
        let app = crypto::expand_with_label(&leaf_secret, "application", &[], crypto::HASH_LEN)?;
        let st = SenderRatchetState {
            handshake_secret: hs,
            handshake_generation: 0,
            application_secret: app,
            application_generation: 0,
        };
        self.sender_state.insert(leaf_index, st.clone());
        Ok(st)
    }
}

pub fn derive_key_nonce(
    secret: &[u8],
    generation: u32,
) -> Result<KeyNonceGeneration, MlsCryptoError> {
    let key = crypto::derive_tree_secret(secret, "key", generation, crypto::AEAD_KEY_LEN)?;
    let nonce = crypto::derive_tree_secret(secret, "nonce", generation, crypto::AEAD_NONCE_LEN)?;
    Ok(KeyNonceGeneration {
        key,
        nonce,
        generation,
    })
}

fn get_leaf_secret(
    node_secrets: &mut BTreeMap<usize, Vec<u8>>,
    leaf_count: usize,
    leaf_index: u32,
) -> Result<Vec<u8>, ScheduleError> {
    // Asked for a leaf the tree does not have, the walk below would run off
    // its edge. Saved state can say such a thing; a message cannot.
    if leaf_index as usize >= leaf_count {
        return Err(ScheduleError::MissingNodeSecret(leaf_index));
    }
    let target_node = tree_math::leaf_to_node(leaf_index as usize);
    if let Some(s) = node_secrets.remove(&target_node) {
        return Ok(s);
    }

    let mut path = vec![tree_math::root(leaf_count)];
    while *path.last().unwrap() != target_node {
        let node = *path.last().unwrap();
        let next = if target_node < node {
            tree_math::left(node)
        } else {
            tree_math::right(node)
        };
        path.push(next);
    }

    let Some(start) = path.iter().rposition(|n| node_secrets.contains_key(n)) else {
        return Err(ScheduleError::MissingNodeSecret(leaf_index));
    };

    let mut current = zeroize::Zeroizing::new(node_secrets.remove(&path[start]).unwrap());
    for k in start..path.len() - 1 {
        let node = path[k];
        let left_s = crypto::expand_with_label(&current, "tree", b"left", crypto::HASH_LEN)?;
        let right_s = crypto::expand_with_label(&current, "tree", b"right", crypto::HASH_LEN)?;
        if path[k + 1] == tree_math::left(node) {
            wipe::insert(node_secrets, tree_math::right(node), right_s);
            current = zeroize::Zeroizing::new(left_s);
        } else {
            wipe::insert(node_secrets, tree_math::left(node), left_s);
            current = zeroize::Zeroizing::new(right_s);
        }
    }
    Ok(std::mem::take(&mut *current))
}
