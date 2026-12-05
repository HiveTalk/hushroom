//! Typed Cordn coordinator API routing identity-bound calls via `stable` signer
//! and anonymous/group calls via `ephemeral` key, plus PublishedKeyPackage verification.

use crate::contextvm::client::{CallOptions, ContextVmClient, ContextVmError, StreamHandle};
use crate::contextvm::contracts::*;
use crate::nostr::event::NostrEvent;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};

#[derive(Clone)]
pub struct CordnCoordinatorApi {
    pub stable: ContextVmClient,
    pub ephemeral: ContextVmClient,
}

impl CordnCoordinatorApi {
    pub fn new(stable: ContextVmClient, ephemeral: ContextVmClient) -> Self {
        Self { stable, ephemeral }
    }

    async fn call_typed<I, O>(
        client: &ContextVmClient,
        tool: &str,
        input: &I,
        retryable: bool,
    ) -> Result<O, ContextVmError>
    where
        I: serde::Serialize,
        O: serde::de::DeserializeOwned,
    {
        let args = serde_json::to_value(input)
            .map_err(|e| ContextVmError::Protocol(format!("serialize {tool}: {e}")))?;
        let opts = CallOptions::from_config(&ContextVmClient_default_cfg(retryable), retryable);
        let raw = client.call(tool, args, Some(opts)).await?;
        serde_json::from_value(raw)
            .map_err(|e| ContextVmError::Protocol(format!("decode {tool}: {e}")))
    }

    pub async fn kp_publish(&self, kp_ref: &str, kp_64: &str) -> Result<KpPublishOutput, ContextVmError> {
        Self::call_typed(
            &self.stable,
            tools::KP_PUBLISH,
            &KpPublishInput {
                kp_ref: kp_ref.to_string(),
                kp_64: kp_64.to_string(),
            },
            true,
        )
        .await
    }

    pub async fn kp_list(&self) -> Result<KpListOutput, ContextVmError> {
        Self::call_typed(&self.ephemeral, tools::KP_LIST, &json!({}), true).await
    }

    pub async fn kp_take(&self, id: &str) -> Result<KpTakeOutput, ContextVmError> {
        Self::call_typed(
            &self.ephemeral,
            tools::KP_TAKE,
            &KpTakeInput { id: id.to_string() },
            false,
        )
        .await
    }

    pub async fn kp_remove(&self, kp_refs: Vec<String>) -> Result<KpRemoveOutput, ContextVmError> {
        Self::call_typed(
            &self.stable,
            tools::KP_REMOVE,
            &KpRemoveInput { kp_refs },
            true,
        )
        .await
    }

    pub async fn welcome_store(
        &self,
        target_pk: &str,
        kp_ref: &str,
        welcome_64: &str,
        after: Option<i64>,
    ) -> Result<WelcomeStoreOutput, ContextVmError> {
        Self::call_typed(
            &self.ephemeral,
            tools::WELCOME_STORE,
            &WelcomeStoreInput {
                target_pk: target_pk.to_string(),
                kp_ref: kp_ref.to_string(),
                welcome_64: welcome_64.to_string(),
                after,
            },
            false,
        )
        .await
    }

    pub async fn welcome_take(
        &self,
        consumed: Vec<ConsumedWelcome>,
    ) -> Result<WelcomeTakeOutput, ContextVmError> {
        Self::call_typed(
            &self.stable,
            tools::WELCOME_TAKE,
            &WelcomeTakeInput { consumed },
            true,
        )
        .await
    }

    pub async fn join_request_store(
        &self,
        gid: &str,
        kp_ref: &str,
    ) -> Result<JoinRequestStoreOutput, ContextVmError> {
        Self::call_typed(
            &self.stable,
            tools::JOIN_REQUEST_STORE,
            &JoinRequestStoreInput {
                gid: gid.to_string(),
                kp_ref: kp_ref.to_string(),
            },
            true,
        )
        .await
    }

    pub async fn join_request_take_many(
        &self,
        groups: Vec<String>,
        consumed: Vec<ConsumedJoinRequest>,
    ) -> Result<JoinRequestTakeManyOutput, ContextVmError> {
        let g = groups.into_iter().map(|gid| GroupIdRef { gid }).collect();
        Self::call_typed(
            &self.ephemeral,
            tools::JOIN_REQUEST_TAKE_MANY,
            &JoinRequestTakeManyInput { groups: g, consumed },
            true,
        )
        .await
    }

    pub async fn msg_post(&self, gid: &str, msg_64: &str) -> Result<MsgPostOutput, ContextVmError> {
        // msg_post MUST NEVER be retried automatically (would duplicate MLS message)
        Self::call_typed(
            &self.ephemeral,
            tools::MSG_POST,
            &MsgPostInput {
                gid: gid.to_string(),
                msg_64: msg_64.to_string(),
            },
            false,
        )
        .await
    }

    pub async fn msg_fetch_many(
        &self,
        groups: Vec<GroupCursor>,
    ) -> Result<MsgFetchManyOutput, ContextVmError> {
        Self::call_typed(
            &self.ephemeral,
            tools::MSG_FETCH_MANY,
            &MsgFetchManyInput { groups },
            true,
        )
        .await
    }

    pub async fn msg_sub_many(&self, groups: Vec<GroupCursor>) -> Result<StreamHandle, ContextVmError> {
        let args = json!({ "groups": groups });
        self.ephemeral.stream(tools::MSG_SUB_MANY, args).await
    }
}

#[allow(non_snake_case)]
fn ContextVmClient_default_cfg(retryable: bool) -> crate::contextvm::client::ContextVmConfig {
    let mut c = crate::contextvm::client::ContextVmConfig::default();
    if !retryable {
        c.retries = 0;
    }
    c
}

/// Verifies `kp_take`'s returned signed inner `kp_publish` Nostr event (`PublishedKeyPackage.kt`).
/// Checks event canonical ID + BIP-340 Schnorr signature, `event.pubkey == expected_pk`,
/// and extracts raw MLS KeyPackage bytes from `params.arguments.kp_64` (or `keyPackageBase64`).
/// The key package must decode, carry a valid signature of its own, and name
/// that same signer in its credential (Cordn spec/00 section 9): the event's
/// signature says who published the package, not whom the package claims to
/// be, and the claim is what the group would show as the new member.
pub fn verify_taken_key_package(
    taken: &TakenKeyPackage,
    expected_pk_hex: &str,
) -> Result<Vec<u8>, String> {
    let expected = expected_pk_hex.trim().to_ascii_lowercase();
    if taken.pk.to_ascii_lowercase() != expected {
        return Err(format!(
            "key package pubkey mismatch: got {}, expected {expected}",
            taken.pk
        ));
    }
    let Some(ev_val) = &taken.event else {
        return Err("coordinator omitted signed kp_publish event".into());
    };
    let ev = NostrEvent::from_json_value(ev_val, None)
        .map_err(|e| format!("invalid kp_publish event: {e}"))?;
    ev.verify()
        .map_err(|e| format!("kp_publish event signature invalid: {e}"))?;
    if ev.pubkey != expected {
        return Err(format!(
            "kp_publish signer {} does not match expected {expected}",
            ev.pubkey
        ));
    }
    let body: Value = serde_json::from_str(&ev.content)
        .map_err(|_| "kp_publish content is not JSON".to_string())?;
    let args = &body["params"]["arguments"];
    let kp_64 = args
        .get("kp_64")
        .or_else(|| args.get("keyPackageBase64"))
        .and_then(Value::as_str)
        .ok_or_else(|| "kp_publish missing kp_64".to_string())?;
    if let Some(ev_ref) = args.get("kp_ref").and_then(Value::as_str) {
        if ev_ref != taken.kp_ref {
            return Err("kp_publish kp_ref mismatch".into());
        }
    }
    let kp_bytes = B64
        .decode(kp_64.as_bytes())
        .map_err(|_| "invalid base64 in kp_64".to_string())?;
    let info = crate::mls::inspect_key_package(&kp_bytes)
        .map_err(|e| format!("malformed key package: {e}"))?;
    if info.identity_hex.to_ascii_lowercase() != expected {
        return Err(format!(
            "key package credential {} does not match its publisher {expected}",
            info.identity_hex
        ));
    }
    Ok(kp_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
    use crate::contextvm::client::ContextVmConfig;
    use crate::nostr::keys::NostrKeys;
    use std::sync::Arc;

    #[tokio::test]
    async fn coordinator_api_routes_stable_and_ephemeral() {
        let relay = Arc::new(InMemoryRelay::new());
        let coord = FakeCordnServer::start(relay.clone());
        let alice_keys = Arc::new(NostrKeys::generate());
        let alice_eph = Arc::new(NostrKeys::generate());
        let api = CordnCoordinatorApi::new(
            ContextVmClient::new(coord.keys.public_key_hex(), alice_keys.clone(), relay.clone(), ContextVmConfig::default()),
            ContextVmClient::new(coord.keys.public_key_hex(), alice_eph, relay.clone(), ContextVmConfig::default()),
        );

        let own_kp = crate::mls::generate_cordn_key_package(alice_keys.public_key_hex(), false)
            .unwrap()
            .kp_bytes;
        let pub_out = api.kp_publish("ref-1", &B64.encode(&own_kp)).await.unwrap();
        assert_eq!(pub_out.kp_ref, "ref-1");

        let list = api.kp_list().await.unwrap();
        assert_eq!(list.key_packages.len(), 1);
        assert_eq!(list.key_packages[0].pk, alice_keys.public_key_hex());

        let taken = api.kp_take(alice_keys.public_key_hex()).await.unwrap();
        let pkg = taken.key_package.unwrap();
        let decoded = verify_taken_key_package(&pkg, alice_keys.public_key_hex()).unwrap();
        assert_eq!(decoded, own_kp);

        // Group post & fetch with None `after` (omits 0)
        let posted = api.msg_post("g1", "aGVsbG8=").await.unwrap();
        assert_eq!(posted.cursor, 1);
        let fetched = api
            .msg_fetch_many(vec![GroupCursor { gid: "g1".into(), after: None }])
            .await
            .unwrap();
        assert_eq!(fetched.messages.len(), 1);
        assert_eq!(fetched.messages[0].msg_64, "aGVsbG8=");
    }

    /// A coordinator API for `keys` on a fake coordinator.
    fn api_for(
        keys: Arc<NostrKeys>,
        coordinator: &FakeCordnServer,
        relay: &Arc<InMemoryRelay>,
    ) -> CordnCoordinatorApi {
        let client = |keys: Arc<NostrKeys>| {
            ContextVmClient::new(
                coordinator.keys.public_key_hex(),
                keys,
                relay.clone(),
                ContextVmConfig::default(),
            )
        };
        CordnCoordinatorApi::new(client(keys), client(Arc::new(NostrKeys::generate())))
    }

    #[tokio::test]
    async fn a_key_package_naming_someone_else_is_refused() {
        let relay = Arc::new(InMemoryRelay::new());
        let coordinator = FakeCordnServer::start(relay.clone());
        let mallory = Arc::new(NostrKeys::generate());
        let alice = NostrKeys::generate();
        let api = api_for(mallory.clone(), &coordinator, &relay);

        // Mallory publishes, under her own signature, a key package whose
        // credential says it is Alice's.
        let as_alice = crate::mls::generate_cordn_key_package(alice.public_key_hex(), false)
            .unwrap()
            .kp_bytes;
        api.kp_publish("ref-alice", &B64.encode(&as_alice)).await.unwrap();
        let taken = api.kp_take(mallory.public_key_hex()).await.unwrap();
        let pkg = taken.key_package.unwrap();
        let refused = verify_taken_key_package(&pkg, mallory.public_key_hex()).unwrap_err();
        assert!(refused.contains("does not match its publisher"), "{refused}");

        // And one that is not a key package at all.
        api.kp_publish("ref-junk", &B64.encode(b"kp-payload-bytes")).await.unwrap();
        let taken = api.kp_take(mallory.public_key_hex()).await.unwrap();
        let pkg = taken.key_package.unwrap();
        let refused = verify_taken_key_package(&pkg, mallory.public_key_hex()).unwrap_err();
        assert!(refused.contains("malformed key package"), "{refused}");
    }
}
