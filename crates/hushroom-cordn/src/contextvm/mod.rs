//! ContextVM Nostr RPC transport: NIP-17/59-style single-layer GiftWrap,
//! CEP-22 oversized transfers, CEP-41 open streams, and typed Cordn coordinator API.

pub mod cep22;
pub mod client;
pub mod contracts;
pub mod coordinator;
pub mod giftwrap;
pub mod records;

pub const KIND_RPC: u16 = 25910;
pub const KIND_WRAP_STORED: u16 = 1059;
pub const KIND_WRAP_EPHEMERAL: u16 = 21059;
pub const SIGNING_ALT: &str = "request to the Cordn coordinator that carries your Staircase chats";

pub const TAG_SUPPORT_ENCRYPTION: &str = "support_encryption";
pub const TAG_SUPPORT_ENCRYPTION_EPHEMERAL: &str = "support_encryption_ephemeral";
pub const TAG_SUPPORT_OVERSIZED_TRANSFER: &str = "support_oversized_transfer";
pub const TAG_SUPPORT_OPEN_STREAM: &str = "support_open_stream";

pub fn default_capability_tags() -> Vec<Vec<String>> {
    vec![
        vec![TAG_SUPPORT_ENCRYPTION.into()],
        vec![TAG_SUPPORT_ENCRYPTION_EPHEMERAL.into()],
        vec![TAG_SUPPORT_OVERSIZED_TRANSFER.into()],
        vec![TAG_SUPPORT_OPEN_STREAM.into()],
    ]
}
