//! MLS handshake & bootstrap structures: KeyPackage, Proposal, Commit, UpdatePath, Welcome, GroupInfo, GroupSecrets.

use crate::mls::crypto::{self, CIPHERSUITE_ID, HpkeCiphertext};
use crate::mls::extensions::{Extension, GroupMetadata, is_last_resort_extensions};
use crate::mls::schedule::GroupContext;
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use crate::mls::tree::{LeafNode, UpdatePathNode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlsKeyPackage {
    pub version: u16,
    pub cipher_suite: u16,
    pub init_key: Vec<u8>,
    pub leaf_node: LeafNode,
    pub extensions: Vec<Extension>,
    pub signature: Vec<u8>,
}

impl TlsEncode for MlsKeyPackage {
    fn encode_tls(&self, w: &mut TlsWriter) {
        self.encode_tbs_into(w);
        w.put_opaque_varint(&self.signature);
    }
}

impl MlsKeyPackage {
    fn encode_tbs_into(&self, w: &mut TlsWriter) {
        w.put_u16(self.version);
        w.put_u16(self.cipher_suite);
        w.put_opaque_varint(&self.init_key);
        self.leaf_node.encode_tls(w);
        w.put_vector_varint(&self.extensions);
    }

    pub fn encode_tbs(&self) -> Vec<u8> {
        let mut w = TlsWriter::default();
        self.encode_tbs_into(&mut w);
        w.into_bytes()
    }

    pub fn reference(&self) -> [u8; 32] {
        crypto::ref_hash("MLS 1.0 KeyPackage Reference", &self.to_tls_bytes())
    }

    pub fn is_last_resort(&self) -> bool {
        is_last_resort_extensions(&self.extensions)
    }

    pub fn verify_signature(&self) -> bool {
        let tbs = self.encode_tbs();
        crypto::verify_with_label(
            &self.leaf_node.signature_key,
            "KeyPackageTBS",
            &tbs,
            &self.signature,
        )
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let version = r.read_u16()?;
        if version != 1 {
            return Err(TlsError::InvalidValue(format!(
                "unsupported MLS version {version}"
            )));
        }
        let cipher_suite = r.read_u16()?;
        if cipher_suite != CIPHERSUITE_ID {
            return Err(TlsError::InvalidValue(format!(
                "unsupported ciphersuite 0x{cipher_suite:04x}"
            )));
        }
        Ok(Self {
            version,
            cipher_suite,
            init_key: r.read_opaque_varint()?,
            leaf_node: LeafNode::decode_tls(r)?,
            extensions: r.read_vector_varint(Extension::decode_tls)?,
            signature: r.read_opaque_varint()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct KeyPackageBundle {
    pub key_package: MlsKeyPackage,
    pub init_private_key: Vec<u8>,
    pub encryption_private_key: Vec<u8>,
    pub signature_private_key: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(KeyPackageBundle {
    init_private_key,
    encryption_private_key,
    signature_private_key,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ProposalType {
    Add = 1,
    Update = 2,
    Remove = 3,
    Psk = 4,
    ReInit = 5,
    ExternalInit = 6,
    GroupContextExtensions = 7,
    AppDataUpdate = 0x0008,
    SelfRemove = 0x000A,
}

impl ProposalType {
    pub fn from_u16(v: u16) -> Result<Self, TlsError> {
        match v {
            1 => Ok(Self::Add),
            2 => Ok(Self::Update),
            3 => Ok(Self::Remove),
            4 => Ok(Self::Psk),
            5 => Ok(Self::ReInit),
            6 => Ok(Self::ExternalInit),
            7 => Ok(Self::GroupContextExtensions),
            0x0008 => Ok(Self::AppDataUpdate),
            0x000A => Ok(Self::SelfRemove),
            _ => Err(TlsError::InvalidValue(format!(
                "unknown ProposalType 0x{v:04x}"
            ))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PskKind {
    External {
        psk_id: Vec<u8>,
    },
    Resumption {
        usage: u8,
        psk_group_id: Vec<u8>,
        psk_epoch: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreSharedKeyId {
    pub kind: PskKind,
    pub psk_nonce: Vec<u8>,
}

impl TlsEncode for PreSharedKeyId {
    fn encode_tls(&self, w: &mut TlsWriter) {
        match &self.kind {
            PskKind::External { psk_id } => {
                w.put_u8(1);
                w.put_opaque_varint(psk_id);
            }
            PskKind::Resumption {
                usage,
                psk_group_id,
                psk_epoch,
            } => {
                w.put_u8(2);
                w.put_u8(*usage);
                w.put_opaque_varint(psk_group_id);
                w.put_u64(*psk_epoch);
            }
        }
        w.put_opaque_varint(&self.psk_nonce);
    }
}

impl PreSharedKeyId {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let psk_type = r.read_u8()?;
        let kind = match psk_type {
            1 => PskKind::External {
                psk_id: r.read_opaque_varint()?,
            },
            2 => PskKind::Resumption {
                usage: r.read_u8()?,
                psk_group_id: r.read_opaque_varint()?,
                psk_epoch: r.read_u64()?,
            },
            other => return Err(TlsError::InvalidValue(format!("unknown PSKType {other}"))),
        };
        let psk_nonce = r.read_opaque_varint()?;
        Ok(Self { kind, psk_nonce })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppDataOp {
    Update(Vec<u8>),
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proposal {
    Add {
        key_package: MlsKeyPackage,
    },
    Update {
        leaf_node: LeafNode,
    },
    Remove {
        removed_leaf_index: u32,
    },
    Psk(PreSharedKeyId),
    ReInit {
        group_id: Vec<u8>,
        version: u16,
        cipher_suite: u16,
        extensions: Vec<Extension>,
    },
    ExternalInit {
        kem_output: Vec<u8>,
    },
    GroupContextExtensions {
        extensions: Vec<Extension>,
    },
    AppDataUpdate {
        component_id: u16,
        op: AppDataOp,
    },
    SelfRemove,
}

impl Proposal {
    pub fn proposal_type(&self) -> ProposalType {
        match self {
            Self::Add { .. } => ProposalType::Add,
            Self::Update { .. } => ProposalType::Update,
            Self::Remove { .. } => ProposalType::Remove,
            Self::Psk { .. } => ProposalType::Psk,
            Self::ReInit { .. } => ProposalType::ReInit,
            Self::ExternalInit { .. } => ProposalType::ExternalInit,
            Self::GroupContextExtensions { .. } => ProposalType::GroupContextExtensions,
            Self::AppDataUpdate { .. } => ProposalType::AppDataUpdate,
            Self::SelfRemove => ProposalType::SelfRemove,
        }
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let ptype = ProposalType::from_u16(r.read_u16()?)?;
        match ptype {
            ProposalType::Add => Ok(Self::Add {
                key_package: MlsKeyPackage::decode_tls(r)?,
            }),
            ProposalType::Update => Ok(Self::Update {
                leaf_node: LeafNode::decode_tls(r)?,
            }),
            ProposalType::Remove => Ok(Self::Remove {
                removed_leaf_index: r.read_u32()?,
            }),
            ProposalType::SelfRemove => Ok(Self::SelfRemove),
            ProposalType::AppDataUpdate => {
                let component_id = r.read_u16()?;
                let op = match r.read_u8()? {
                    1 => AppDataOp::Update(r.read_opaque_varint()?),
                    2 => AppDataOp::Remove,
                    other => {
                        return Err(TlsError::InvalidValue(format!(
                            "unknown AppDataUpdate op {other}"
                        )));
                    }
                };
                Ok(Self::AppDataUpdate { component_id, op })
            }
            ProposalType::GroupContextExtensions => Ok(Self::GroupContextExtensions {
                extensions: r.read_vector_varint(Extension::decode_tls)?,
            }),
            ProposalType::Psk => Ok(Self::Psk(PreSharedKeyId::decode_tls(r)?)),
            ProposalType::ReInit => Ok(Self::ReInit {
                group_id: r.read_opaque_varint()?,
                version: r.read_u16()?,
                cipher_suite: r.read_u16()?,
                extensions: r.read_vector_varint(Extension::decode_tls)?,
            }),
            ProposalType::ExternalInit => Ok(Self::ExternalInit {
                kem_output: r.read_opaque_varint()?,
            }),
        }
    }
}

impl TlsEncode for Proposal {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.proposal_type() as u16);
        match self {
            Self::Add { key_package } => key_package.encode_tls(w),
            Self::Update { leaf_node } => leaf_node.encode_tls(w),
            Self::Remove { removed_leaf_index } => w.put_u32(*removed_leaf_index),
            Self::SelfRemove => {}
            Self::GroupContextExtensions { extensions } => w.put_vector_varint(extensions),
            Self::AppDataUpdate { component_id, op } => {
                w.put_u16(*component_id);
                match op {
                    AppDataOp::Update(data) => {
                        w.put_u8(1);
                        w.put_opaque_varint(data);
                    }
                    AppDataOp::Remove => w.put_u8(2),
                }
            }
            Self::Psk(psk) => psk.encode_tls(w),
            Self::ReInit {
                group_id,
                version,
                cipher_suite,
                extensions,
            } => {
                w.put_opaque_varint(group_id);
                w.put_u16(*version);
                w.put_u16(*cipher_suite);
                w.put_vector_varint(extensions);
            }
            Self::ExternalInit { kem_output } => w.put_opaque_varint(kem_output),
        }
    }
}

// A commit holds a handful of these for as long as it is being read or
// written; a box around the proposal would cost more than the room it saves.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalOrRef {
    Inline(Proposal),
    Reference(Vec<u8>),
}

impl TlsEncode for ProposalOrRef {
    fn encode_tls(&self, w: &mut TlsWriter) {
        match self {
            Self::Inline(p) => {
                w.put_u8(1);
                p.encode_tls(w);
            }
            Self::Reference(r) => {
                w.put_u8(2);
                w.put_opaque_varint(r);
            }
        }
    }
}

impl ProposalOrRef {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        match r.read_u8()? {
            1 => Ok(Self::Inline(Proposal::decode_tls(r)?)),
            2 => Ok(Self::Reference(r.read_opaque_varint()?)),
            t => Err(TlsError::InvalidValue(format!(
                "unknown ProposalOrRef type {t}"
            ))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePath {
    pub leaf_node: LeafNode,
    pub nodes: Vec<UpdatePathNode>,
}

impl TlsEncode for UpdatePath {
    fn encode_tls(&self, w: &mut TlsWriter) {
        self.leaf_node.encode_tls(w);
        w.put_vector_varint(&self.nodes);
    }
}

impl UpdatePath {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            leaf_node: LeafNode::decode_tls(r)?,
            nodes: r.read_vector_varint(UpdatePathNode::decode_tls)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub proposals: Vec<ProposalOrRef>,
    pub update_path: Option<UpdatePath>,
}

impl TlsEncode for Commit {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_vector_varint(&self.proposals);
        w.put_optional(self.update_path.as_ref());
    }
}

impl Commit {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            proposals: r.read_vector_varint(ProposalOrRef::decode_tls)?,
            update_path: r.read_optional(UpdatePath::decode_tls)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptedGroupSecrets {
    pub new_member: Vec<u8>,
    pub encrypted_group_secrets: HpkeCiphertext,
}

impl TlsEncode for EncryptedGroupSecrets {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.new_member);
        self.encrypted_group_secrets.encode_tls(w);
    }
}

impl EncryptedGroupSecrets {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            new_member: r.read_opaque_varint()?,
            encrypted_group_secrets: HpkeCiphertext::decode_tls(r)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub cipher_suite: u16,
    pub secrets: Vec<EncryptedGroupSecrets>,
    pub encrypted_group_info: Vec<u8>,
}

impl TlsEncode for Welcome {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.cipher_suite);
        w.put_vector_varint(&self.secrets);
        w.put_opaque_varint(&self.encrypted_group_info);
    }
}

impl Welcome {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            cipher_suite: r.read_u16()?,
            secrets: r.read_vector_varint(EncryptedGroupSecrets::decode_tls)?,
            encrypted_group_info: r.read_opaque_varint()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInfo {
    pub group_context: GroupContext,
    pub extensions: Vec<Extension>,
    pub confirmation_tag: Vec<u8>,
    pub signer: u32,
    pub signature: Vec<u8>,
}

impl TlsEncode for GroupInfo {
    fn encode_tls(&self, w: &mut TlsWriter) {
        self.encode_tbs_into(w);
        w.put_opaque_varint(&self.signature);
    }
}

impl GroupInfo {
    fn encode_tbs_into(&self, w: &mut TlsWriter) {
        self.group_context.encode_tls(w);
        w.put_vector_varint(&self.extensions);
        w.put_opaque_varint(&self.confirmation_tag);
        w.put_u32(self.signer);
    }

    pub fn encode_tbs(&self) -> Vec<u8> {
        let mut w = TlsWriter::default();
        self.encode_tbs_into(&mut w);
        w.into_bytes()
    }

    pub fn verify_signature(&self, signer_signature_key: &[u8]) -> bool {
        crypto::verify_with_label(
            signer_signature_key,
            "GroupInfoTBS",
            &self.encode_tbs(),
            &self.signature,
        )
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            group_context: GroupContext::decode_tls(r)?,
            extensions: r.read_vector_varint(Extension::decode_tls)?,
            confirmation_tag: r.read_opaque_varint()?,
            signer: r.read_u32()?,
            signature: r.read_opaque_varint()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupSecrets {
    pub joiner_secret: Vec<u8>,
    pub path_secret: Option<Vec<u8>>,
    pub psks: Vec<PreSharedKeyId>,
}

crate::mls::wipe::wipe_on_drop!(GroupSecrets {
    joiner_secret,
    path_secret
});

impl TlsEncode for GroupSecrets {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.joiner_secret);
        match &self.path_secret {
            Some(ps) => {
                w.put_u8(1);
                w.put_opaque_varint(ps);
            }
            None => w.put_u8(0),
        }
        w.put_vector_varint(&self.psks);
    }
}

impl GroupSecrets {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let joiner_secret = r.read_opaque_varint()?;
        let path_secret = r.read_optional(|rd| rd.read_opaque_varint())?;
        let psks = r.read_vector_varint(PreSharedKeyId::decode_tls)?;
        Ok(Self {
            joiner_secret,
            path_secret,
            psks,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalSummary {
    Add {
        identity_hex: String,
        kp_ref_hex: String,
    },
    Remove {
        leaf_index: u32,
        identity_hex: Option<String>,
    },
    Update,
    GroupContextExtensions {
        new_metadata: Option<GroupMetadata>,
    },
    Other(String),
}
