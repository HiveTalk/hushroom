//! Single-layer GiftWrap (`kind = 1059` / `21059`) wrapping signed Nostr events via NIP-44 v2.

use crate::contextvm::{KIND_WRAP_EPHEMERAL, KIND_WRAP_STORED};
use crate::nostr::event::NostrEvent;
use crate::nostr::keys::NostrKeys;
use crate::nostr::signer::AccountSigner;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unwrapped {
    pub inner: NostrEvent,
    pub wrap_kind: u16,
}

pub fn is_wrap_kind(kind: u16) -> bool {
    kind == KIND_WRAP_STORED || kind == KIND_WRAP_EPHEMERAL
}

pub fn wrap_event(
    inner: &NostrEvent,
    recipient_pubkey_hex: &str,
    wrap_kind: u16,
    created_at: i64,
) -> Result<NostrEvent, String> {
    if !is_wrap_kind(wrap_kind) {
        return Err(format!("unsupported wrap kind {wrap_kind}"));
    }
    let pk_bytes = hex::decode(recipient_pubkey_hex.trim())
        .map_err(|_| "invalid recipient pubkey hex".to_string())?;
    let recipient32: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| "recipient pubkey must be 32 bytes".to_string())?;
    let ephemeral = NostrKeys::generate();
    let sealed = ephemeral
        .nip44_encrypt(&recipient32, &inner.serialize_for_client())
        .map_err(|e| format!("giftwrap encrypt failed: {e}"))?;
    NostrEvent::build_signed(
        &ephemeral,
        created_at,
        wrap_kind,
        vec![vec!["p".into(), recipient_pubkey_hex.to_ascii_lowercase()]],
        sealed,
    )
    .map_err(|e| format!("giftwrap sign failed: {e}"))
}

pub fn unwrap_event(wrap: &NostrEvent, recipient: &NostrKeys) -> Option<Unwrapped> {
    if !is_wrap_kind(wrap.kind) {
        return None;
    }
    let sender_bytes = hex::decode(&wrap.pubkey).ok()?;
    let sender32: [u8; 32] = sender_bytes.try_into().ok()?;
    let inner_json = recipient.nip44_decrypt(&sender32, &wrap.content).ok()?;
    let inner = NostrEvent::parse_and_verify(&inner_json).ok()?;
    Some(Unwrapped {
        inner,
        wrap_kind: wrap.kind,
    })
}

pub async fn unwrap_event_with_signer(
    wrap: &NostrEvent,
    recipient: &AccountSigner,
) -> Option<Unwrapped> {
    if !is_wrap_kind(wrap.kind) {
        return None;
    }
    let sender_bytes = hex::decode(&wrap.pubkey).ok()?;
    let sender32: [u8; 32] = sender_bytes.try_into().ok()?;
    let inner_json = recipient
        .nip44_decrypt(&sender32, &wrap.content)
        .await
        .ok()?;
    let inner = NostrEvent::parse_and_verify(&inner_json).ok()?;
    Some(Unwrapped {
        inner,
        wrap_kind: wrap.kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_unwrap_both_kinds() {
        let client = NostrKeys::generate();
        let server = NostrKeys::generate();
        let inner = NostrEvent::build_signed(
            &client,
            1_700_000_000,
            crate::contextvm::KIND_RPC,
            vec![vec!["p".into(), server.public_key_hex().to_string()]],
            r#"{"jsonrpc":"2.0","id":"r1","method":"tools/call"}"#,
        )
        .unwrap();

        for kind in [KIND_WRAP_STORED, KIND_WRAP_EPHEMERAL] {
            let w = wrap_event(&inner, server.public_key_hex(), kind, 1_700_000_100).unwrap();
            assert_eq!(w.kind, kind);
            assert_ne!(w.pubkey, client.public_key_hex());
            assert_eq!(w.tags, vec![vec!["p", server.public_key_hex()]]);

            let u = unwrap_event(&w, &server).expect("unwrap");
            assert_eq!(u.wrap_kind, kind);
            assert_eq!(u.inner.id, inner.id);
            assert_eq!(u.inner.pubkey, client.public_key_hex());
            assert_eq!(u.inner.content, inner.content);
        }

        // Wrong recipient fails closed
        let w = wrap_event(&inner, server.public_key_hex(), KIND_WRAP_STORED, 0).unwrap();
        assert!(unwrap_event(&w, &client).is_none());

        // Non-wrap kind rejected
        let plain =
            NostrEvent::build_signed(&client, 0, 1, w.tags.clone(), w.content.clone()).unwrap();
        assert!(unwrap_event(&plain, &server).is_none());
    }
}
