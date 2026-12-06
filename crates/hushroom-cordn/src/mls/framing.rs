//! MLS framing (RFC 9420 §6): MlsMessage, PublicMessage, PrivateMessage, Sender, FramedContentTBS.

use crate::mls::messages::{Commit, Proposal};
use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};

pub const MLS_VERSION_10: u16 = 1;
pub const MAX_AAD_BYTES: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum WireFormat {
    PublicMessage = 1,
    PrivateMessage = 2,
    Welcome = 3,
    GroupInfo = 4,
    KeyPackage = 5,
}

impl WireFormat {
    pub fn from_u16(v: u16) -> Result<Self, TlsError> {
        match v {
            1 => Ok(Self::PublicMessage),
            2 => Ok(Self::PrivateMessage),
            3 => Ok(Self::Welcome),
            4 => Ok(Self::GroupInfo),
            5 => Ok(Self::KeyPackage),
            _ => Err(TlsError::InvalidValue(format!("unknown WireFormat {v}"))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ContentType {
    Application = 1,
    Proposal = 2,
    Commit = 3,
}

impl ContentType {
    pub fn from_u8(v: u8) -> Result<Self, TlsError> {
        match v {
            1 => Ok(Self::Application),
            2 => Ok(Self::Proposal),
            3 => Ok(Self::Commit),
            _ => Err(TlsError::InvalidValue(format!("unknown ContentType {v}"))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SenderType {
    Member = 1,
    External = 2,
    NewMemberProposal = 3,
    NewMemberCommit = 4,
}

impl SenderType {
    pub fn from_u8(v: u8) -> Result<Self, TlsError> {
        match v {
            1 => Ok(Self::Member),
            2 => Ok(Self::External),
            3 => Ok(Self::NewMemberProposal),
            4 => Ok(Self::NewMemberCommit),
            _ => Err(TlsError::InvalidValue(format!("unknown SenderType {v}"))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sender {
    pub sender_type: SenderType,
    pub leaf_index: u32,
}

pub fn encode_sender_into(w: &mut TlsWriter, sender: Sender) {
    sender.encode_tls(w);
}

impl TlsEncode for Sender {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u8(self.sender_type as u8);
        match self.sender_type {
            SenderType::Member | SenderType::External => w.put_u32(self.leaf_index),
            SenderType::NewMemberProposal | SenderType::NewMemberCommit => {}
        }
    }
}

impl Sender {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let sender_type = SenderType::from_u8(r.read_u8()?)?;
        let leaf_index = match sender_type {
            SenderType::Member | SenderType::External => r.read_u32()?,
            SenderType::NewMemberProposal | SenderType::NewMemberCommit => 0,
        };
        Ok(Self {
            sender_type,
            leaf_index,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlsMessage {
    pub version: u16,
    pub wire_format: WireFormat,
    pub payload: Vec<u8>,
}

impl TlsEncode for MlsMessage {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_u16(self.version);
        w.put_u16(self.wire_format as u16);
        w.put_bytes(&self.payload);
    }
}

impl MlsMessage {
    pub fn from_public_message(pm: &PublicMessage) -> Self {
        Self {
            version: MLS_VERSION_10,
            wire_format: WireFormat::PublicMessage,
            payload: pm.to_tls_bytes(),
        }
    }

    pub fn from_private_message(pm: &PrivateMessage) -> Self {
        Self {
            version: MLS_VERSION_10,
            wire_format: WireFormat::PrivateMessage,
            payload: pm.to_tls_bytes(),
        }
    }

    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let version = r.read_u16()?;
        if version != MLS_VERSION_10 {
            return Err(TlsError::InvalidValue(format!(
                "unsupported MLS version {version}"
            )));
        }
        let wire_format = WireFormat::from_u16(r.read_u16()?)?;
        let payload = r.read_remaining_bytes();
        Ok(Self {
            version,
            wire_format,
            payload,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicMessage {
    pub group_id: Vec<u8>,
    pub epoch: u64,
    pub sender: Sender,
    pub authenticated_data: Vec<u8>,
    pub content_type: ContentType,
    /// Raw encoded Proposal/Commit struct, OR raw application_data payload bytes.
    pub content: Vec<u8>,
    pub signature: Vec<u8>,
    pub confirmation_tag: Option<Vec<u8>>,
    pub membership_tag: Option<Vec<u8>>,
}

impl TlsEncode for PublicMessage {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.group_id);
        w.put_u64(self.epoch);
        self.sender.encode_tls(w);
        w.put_opaque_varint(&self.authenticated_data);
        w.put_u8(self.content_type as u8);
        match self.content_type {
            ContentType::Application => w.put_opaque_varint(&self.content),
            ContentType::Proposal | ContentType::Commit => w.put_bytes(&self.content),
        }
        w.put_opaque_varint(&self.signature);
        if self.content_type == ContentType::Commit {
            w.put_opaque_varint(self.confirmation_tag.as_deref().unwrap_or(&[]));
        }
        if self.sender.sender_type == SenderType::Member {
            w.put_opaque_varint(self.membership_tag.as_deref().unwrap_or(&[]));
        }
    }
}

impl PublicMessage {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let group_id = r.read_opaque_varint()?;
        let epoch = r.read_u64()?;
        let sender = Sender::decode_tls(r)?;
        let authenticated_data = r.read_opaque_varint()?;
        if authenticated_data.len() > MAX_AAD_BYTES {
            return Err(TlsError::InvalidValue("PublicMessage AAD too large".into()));
        }
        let content_type = ContentType::from_u8(r.read_u8()?)?;
        let content = match content_type {
            ContentType::Application => r.read_opaque_varint()?,
            ContentType::Proposal => Proposal::decode_tls(r)?.to_tls_bytes(),
            ContentType::Commit => Commit::decode_tls(r)?.to_tls_bytes(),
        };
        let signature = r.read_opaque_varint()?;
        let confirmation_tag = if content_type == ContentType::Commit {
            Some(r.read_opaque_varint()?)
        } else {
            None
        };
        let membership_tag = if sender.sender_type == SenderType::Member && r.has_remaining() {
            Some(r.read_opaque_varint()?)
        } else {
            None
        };
        Ok(Self {
            group_id,
            epoch,
            sender,
            authenticated_data,
            content_type,
            content,
            signature,
            confirmation_tag,
            membership_tag,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateMessage {
    pub group_id: Vec<u8>,
    pub epoch: u64,
    pub content_type: ContentType,
    pub authenticated_data: Vec<u8>,
    pub encrypted_sender_data: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl TlsEncode for PrivateMessage {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.group_id);
        w.put_u64(self.epoch);
        w.put_u8(self.content_type as u8);
        w.put_opaque_varint(&self.authenticated_data);
        w.put_opaque_varint(&self.encrypted_sender_data);
        w.put_opaque_varint(&self.ciphertext);
    }
}

impl PrivateMessage {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        let group_id = r.read_opaque_varint()?;
        let epoch = r.read_u64()?;
        let content_type = ContentType::from_u8(r.read_u8()?)?;
        let authenticated_data = r.read_opaque_varint()?;
        if authenticated_data.len() > MAX_AAD_BYTES {
            return Err(TlsError::InvalidValue(
                "PrivateMessage AAD too large".into(),
            ));
        }
        let encrypted_sender_data = r.read_opaque_varint()?;
        if encrypted_sender_data.len() > MAX_AAD_BYTES {
            return Err(TlsError::InvalidValue(
                "encrypted_sender_data too large".into(),
            ));
        }
        let ciphertext = r.read_opaque_varint()?;
        Ok(Self {
            group_id,
            epoch,
            content_type,
            authenticated_data,
            encrypted_sender_data,
            ciphertext,
        })
    }
}
