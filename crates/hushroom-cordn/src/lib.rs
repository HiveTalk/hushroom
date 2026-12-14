//! Native Rust implementation of the Staircase / Cordn protocol:
//! Nostr (keys, Schnorr, NIP-44, NIP-19/42, relays, profiles), ContextVM RPC/CEP-22/41,
//! MLS `0x0001` (`mls-quartz` compatible), encrypted chat codecs, Blossom media, backups, and runtime.

pub mod blossom;
pub mod calls;
pub mod chat;
pub mod codec;
pub mod contextvm;
pub mod device_key;
pub mod group_ref;
pub mod instance;
pub mod linked_media;
pub mod links;
mod locks;
pub mod md;
pub mod mls;
pub mod nostr;
pub mod part_file;
pub mod runtime;
pub mod secret;
pub mod store;
mod supervise;

pub use store::can_restore;

/// Minimal sanity symbol checked at startup by `hushroom_core::check_build()`.
pub fn smoke_check() {
    let _ = instance::active().default_coordinator();
    let keys = nostr::NostrKeys::generate();
    let _ = mls::CordnGroup::create("smoke-gid", keys.public_key_hex(), None);
}
