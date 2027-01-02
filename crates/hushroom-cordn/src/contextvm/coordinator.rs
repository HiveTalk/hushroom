//! Typed Cordn coordinator API routing identity-bound calls via `stable` signer
//! and anonymous/group calls via `ephemeral` key, plus PublishedKeyPackage verification.

use crate::contextvm::client::{
    CallOptions, ContextVmClient, ContextVmError, CoordinatorServerInfo, StreamAbort, StreamItem,
};
use crate::contextvm::contracts::*;
use crate::nostr::event::NostrEvent;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use tokio::sync::mpsc;

/// How many records one page asks for. A coordinator may give fewer, and
/// one from before bounded pages ignores the number and sends everything.
pub const PAGE_LIMIT: usize = 500;

/// The most pages one read follows. A coordinator can answer every page
/// with a continuation that differs from the last, and a read is made with
/// its group's lock held, so one without an end would stop that group for
/// good. At [`PAGE_LIMIT`] records a page this is five million records,
/// far past any backlog.
const MOST_PAGES: usize = 10_000;

/// The continuations one read has followed.
#[derive(Default)]
struct Asked(HashSet<String>);

impl Asked {
    /// Notes that `request` is about to be sent, or refuses it: a
    /// continuation seen before would go round for ever, and so would one
    /// more page than a read may have.
    fn note(&mut self, tool: &str, request: &Value) -> Result<(), ContextVmError> {
        if self.0.len() >= MOST_PAGES {
            return Err(ContextVmError::Protocol(format!(
                "coordinator gave more than {MOST_PAGES} pages for one {tool}"
            )));
        }
        if !self.0.insert(request.to_string()) {
            return Err(ContextVmError::Protocol(format!(
                "coordinator returned a repeating {tool} continuation"
            )));
        }
        Ok(())
    }
}
/// The most acknowledgements one request carries; the reference coordinator
/// refuses a request with more.
pub const ACKS_PER_REQUEST: usize = 500;
/// The most identities one `kp_list` request names with `search`; the
/// reference coordinator refuses a request with more.
pub const KP_SEARCH_MOST: usize = 500;
/// The most groups one request names; the reference coordinator refuses a
/// request with more. An account with more groups than this on one
/// coordinator reads them in parts.
pub const GROUPS_PER_REQUEST: usize = 500;

/// The most a coordinator takes for one sealed message, commit or welcome,
/// counted in bytes before base64 (`MAX_COORDINATOR_MLS_PAYLOAD_BYTES` in
/// `@cordn/core` since 0.7.0). It is the reference server's limit and not a
/// rule of the protocol, but every coordinator in use runs that server.
pub const PAYLOAD_MOST: usize = 1024 * 1024;

/// Whether the base64 text of a sealed message, commit or welcome is one a
/// coordinator takes. The coordinator counts the characters, as this does.
pub fn payload_fits(base64: &str) -> bool {
    base64.len() <= PAYLOAD_MOST.div_ceil(3) * 4
}

/// One bounded read, followed a page at a time (spec/00 section 5.1).
///
/// The coordinator answers a page with `next`, the whole request for the
/// page after it. That request is sent back as it came: it holds the upper
/// bound taken when the read began, which nothing here could rebuild.
struct Pages {
    client: ContextVmClient,
    tool: &'static str,
    next: Option<Value>,
    asked: Asked,
}

impl Pages {
    fn new(client: &ContextVmClient, tool: &'static str, mut first: Value) -> Self {
        first["limit"] = json!(PAGE_LIMIT);
        Self {
            client: client.clone(),
            tool,
            next: Some(first),
            asked: Asked::default(),
        }
    }

    /// The next page, or `None` once the last answer named no continuation.
    async fn page<O: serde::de::DeserializeOwned>(&mut self) -> Result<Option<O>, ContextVmError> {
        let Some(request) = self.next.take() else {
            return Ok(None);
        };
        let tool = self.tool;
        self.asked.note(tool, &request)?;
        let opts = CallOptions::from_config(&ContextVmClient_default_cfg(true), true);
        let raw = self.client.call(tool, request, Some(opts)).await?;
        self.next = raw.get("next").filter(|next| !next.is_null()).cloned();
        serde_json::from_value(raw)
            .map(Some)
            .map_err(|e| ContextVmError::Protocol(format!("decode {tool}: {e}")))
    }

    /// Every page's records, in the order the coordinator gave them.
    async fn all<O, T>(mut self, records: impl Fn(O) -> Vec<T>) -> Result<Vec<T>, ContextVmError>
    where
        O: serde::de::DeserializeOwned,
    {
        let mut all = Vec::new();
        while let Some(page) = self.page::<O>().await? {
            all.extend(records(page));
        }
        Ok(all)
    }
}

/// A group-message read in progress. Each page can be taken in before the
/// next is asked for, so a long backlog is neither held in memory at once
/// nor lost whole when a later page fails.
///
/// More groups than one request may name are read a part at a time, each
/// part to its end before the next begins.
pub struct MessagePages(VecDeque<Pages>);

impl MessagePages {
    /// The next page of messages, or `None` when the read is complete.
    pub async fn next_page(&mut self) -> Result<Option<Vec<GroupMessageRecord>>, ContextVmError> {
        while let Some(part) = self.0.front_mut() {
            if let Some(page) = part.page::<MsgFetchManyOutput>().await? {
                return Ok(Some(page.messages));
            }
            self.0.pop_front();
        }
        Ok(None)
    }
}

/// Messages as the coordinator sends them, for as long as it is kept.
///
/// More groups than one request may name are subscribed to in parts. Each
/// part's chunks are put back into records on their own, since a record may
/// be cut across chunks (spec/00 section 5.3), and the records of all parts
/// come out here.
pub struct MessageSubscription {
    records: mpsc::UnboundedReceiver<Option<GroupMessageRecord>>,
    parts: Vec<StreamAbort>,
}

impl MessageSubscription {
    /// The next message, or `None` once any part of the subscription has
    /// ended: what is left of it would no longer cover every group, so the
    /// caller subscribes again.
    pub async fn next(&mut self) -> Option<GroupMessageRecord> {
        self.records.recv().await.flatten()
    }

    /// Ends every part.
    pub fn abort(&self, reason: &str) {
        for part in &self.parts {
            part.abort(reason);
        }
    }
}

impl Drop for MessageSubscription {
    fn drop(&mut self) {
        // A part that already ended does not hear this.
        self.abort("subscription dropped");
    }
}

/// Sends acknowledgements that will not fit one request ahead of the read.
///
/// Each part rides a read of one record, which is thrown away: it was not
/// acknowledged, so the read that follows returns it again. What is left
/// to send with that read is returned.
async fn send_leading_acks<A: serde::Serialize>(
    client: &ContextVmClient,
    tool: &'static str,
    request: &Value,
    mut consumed: Vec<A>,
) -> Result<Vec<A>, ContextVmError> {
    while consumed.len() > ACKS_PER_REQUEST {
        let rest = consumed.split_off(ACKS_PER_REQUEST);
        let mut part = request.clone();
        part["consumed"] = serde_json::to_value(&consumed)
            .map_err(|e| ContextVmError::Protocol(format!("serialize {tool}: {e}")))?;
        part["limit"] = json!(1);
        let opts = CallOptions::from_config(&ContextVmClient_default_cfg(true), true);
        client.call(tool, part, Some(opts)).await?;
        consumed = rest;
    }
    Ok(consumed)
}

/// `input` as the JSON a request starts from.
fn request_of<I: serde::Serialize>(tool: &str, input: &I) -> Result<Value, ContextVmError> {
    serde_json::to_value(input)
        .map_err(|e| ContextVmError::Protocol(format!("serialize {tool}: {e}")))
}

#[derive(Clone)]
pub struct CordnCoordinatorApi {
    pub stable: ContextVmClient,
    pub ephemeral: ContextVmClient,
    /// The most groups a request names: `GROUPS_PER_REQUEST`, unless a test
    /// has a coordinator that takes fewer.
    pub groups_per_request: usize,
}

impl CordnCoordinatorApi {
    pub fn new(stable: ContextVmClient, ephemeral: ContextVmClient) -> Self {
        Self {
            stable,
            ephemeral,
            groups_per_request: GROUPS_PER_REQUEST,
        }
    }

    pub async fn shutdown(&self) {
        self.stable.shutdown().await;
        self.ephemeral.shutdown().await;
    }

    /// The coordinator's self-description harvested from its answers
    /// (CEP-35). The stable and ephemeral clients keep separate stores;
    /// whichever answered first fills each field.
    pub fn server_info(&self) -> CoordinatorServerInfo {
        let stable = self.stable.server_info();
        let ephemeral = self.ephemeral.server_info();
        CoordinatorServerInfo {
            name: stable.name.or(ephemeral.name),
            about: stable.about.or(ephemeral.about),
            website: stable.website.or(ephemeral.website),
            picture: stable.picture.or(ephemeral.picture),
        }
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

    pub async fn kp_publish(
        &self,
        kp_ref: &str,
        kp_64: &str,
    ) -> Result<KpPublishOutput, ContextVmError> {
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

    /// Every key package the coordinator lists, read in pages.
    ///
    /// This asks for all identities and never names one with `search`: the
    /// call goes out under the key that reads groups, and naming our own
    /// identity there would tie the two together.
    pub async fn kp_list(&self) -> Result<KpListOutput, ContextVmError> {
        let key_packages = Pages::new(&self.ephemeral, tools::KP_LIST, json!({}))
            .all(|page: KpListOutput| page.key_packages)
            .await?;
        Ok(KpListOutput { key_packages })
    }

    /// The newest key packages the coordinator lists, of everyone, one
    /// page of at most `limit` and newest first.
    ///
    /// The page's continuation is not followed: this is a look at who can
    /// be invited, not a roster. It goes out under the key that reads
    /// groups and names no one, as [`Self::kp_list`] does. A coordinator
    /// from before bounded pages ignores `limit` and answers with every
    /// package, oldest first; the newest `limit` of those are kept.
    pub async fn kp_list_page(&self, limit: usize) -> Result<Vec<KeyPackageMeta>, ContextVmError> {
        let tool = tools::KP_LIST;
        let opts = CallOptions::from_config(&ContextVmClient_default_cfg(true), true);
        let raw = self
            .ephemeral
            .call(tool, json!({ "limit": limit }), Some(opts))
            .await?;
        let page: KpListOutput = serde_json::from_value(raw)
            .map_err(|e| ContextVmError::Protocol(format!("decode {tool}: {e}")))?;
        let mut listed = page.key_packages;
        listed.sort_by_key(|k| std::cmp::Reverse(k.at));
        listed.truncate(limit);
        Ok(listed)
    }

    /// The key packages the coordinator lists for the people named, as
    /// lowercase hex, every page of them, newest first.
    ///
    /// Naming people goes out under the account's key, as
    /// [`Self::kp_list_own`] does: the key that reads groups never asks
    /// for one identity. At most [`KP_SEARCH_MOST`] are named a request,
    /// and a coordinator from before `search` answers with everyone's, so
    /// what comes back is kept only where it is someone named.
    pub async fn kp_list_named(
        &self,
        people: &[String],
    ) -> Result<Vec<KeyPackageMeta>, ContextVmError> {
        let mut found = Vec::new();
        for part in people.chunks(KP_SEARCH_MOST) {
            let wanted: HashSet<&str> = part.iter().map(String::as_str).collect();
            let listed = Pages::new(&self.stable, tools::KP_LIST, json!({ "search": part }))
                .all(|page: KpListOutput| page.key_packages)
                .await?;
            found.extend(
                listed
                    .into_iter()
                    .filter(|k| wanted.contains(k.pk.to_ascii_lowercase().as_str())),
            );
        }
        found.sort_by_key(|k| std::cmp::Reverse(k.at));
        Ok(found)
    }

    /// This account's own key packages on the coordinator, newest first.
    ///
    /// It names the account with `search` and so goes out under the
    /// account's key, the one that publishes those packages already; the
    /// key that reads groups never asks for one identity. A coordinator
    /// from before `search` answers with everyone's, so what comes back is
    /// kept only where it is this account's.
    pub async fn kp_list_own(&self, own_pk: &str) -> Result<Vec<KeyPackageMeta>, ContextVmError> {
        let listed = Pages::new(&self.stable, tools::KP_LIST, json!({ "search": [own_pk] }))
            .all(|page: KpListOutput| page.key_packages)
            .await?;
        Ok(listed
            .into_iter()
            .filter(|k| k.pk.eq_ignore_ascii_case(own_pk))
            .collect())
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
        let tool = tools::WELCOME_TAKE;
        let consumed = send_leading_acks(&self.stable, tool, &json!({}), consumed).await?;
        let first = request_of(tool, &WelcomeTakeInput { consumed })?;
        let welcomes = Pages::new(&self.stable, tool, first)
            .all(|page: WelcomeTakeOutput| page.welcomes)
            .await?;
        Ok(WelcomeTakeOutput { welcomes })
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
        let tool = tools::JOIN_REQUEST_TAKE_MANY;
        let mut consumed = consumed;
        let mut requests = Vec::new();
        let parts: Vec<&[String]> = groups.chunks(self.groups_per_request).collect();
        for (index, part) in parts.iter().enumerate() {
            // An acknowledgement goes with the part that names its group;
            // one for a group no longer asked about goes with the last.
            let (with_part, later): (Vec<_>, Vec<_>) = consumed
                .into_iter()
                .partition(|ack| index + 1 == parts.len() || part.contains(&ack.gid));
            consumed = later;
            let groups: Vec<GroupIdRef> = part
                .iter()
                .map(|gid| GroupIdRef { gid: gid.clone() })
                .collect();
            let with_part = send_leading_acks(
                &self.ephemeral,
                tool,
                &json!({ "groups": groups }),
                with_part,
            )
            .await?;
            let first = request_of(
                tool,
                &JoinRequestTakeManyInput {
                    groups,
                    consumed: with_part,
                },
            )?;
            requests.extend(
                Pages::new(&self.ephemeral, tool, first)
                    .all(|page: JoinRequestTakeManyOutput| page.requests)
                    .await?,
            );
        }
        Ok(JoinRequestTakeManyOutput { requests })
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

    /// Posts an ephemeral live signal to `gid` (e.g. typing indicators, presence).
    /// Live frames carry no durable cursor and are not persisted by the coordinator.
    pub async fn msg_post_live(
        &self,
        gid: &str,
        msg_64: &str,
    ) -> Result<MsgPostLiveOutput, ContextVmError> {
        Self::call_typed(
            &self.ephemeral,
            tools::MSG_POST_LIVE,
            &MsgPostLiveInput {
                gid: gid.to_string(),
                msg_64: msg_64.to_string(),
            },
            false,
        )
        .await
    }

    /// Posts multiple live signals across groups in a single coordinator call.
    pub async fn msg_post_live_many(
        &self,
        messages: Vec<MsgPostLiveInput>,
    ) -> Result<MsgPostLiveManyOutput, ContextVmError> {
        Self::call_typed(
            &self.ephemeral,
            tools::MSG_POST_LIVE_MANY,
            &MsgPostLiveManyInput { messages },
            false,
        )
        .await
    }

    /// Starts reading what the groups hold after their cursors, a page at
    /// a time. Nothing is asked of the coordinator until the first page is.
    pub fn msg_fetch_pages(&self, groups: Vec<GroupCursor>) -> MessagePages {
        MessagePages(
            groups
                .chunks(self.groups_per_request)
                .map(|part| {
                    Pages::new(
                        &self.ephemeral,
                        tools::MSG_FETCH_MANY,
                        json!({ "groups": part }),
                    )
                })
                .collect(),
        )
    }

    /// Everything the groups hold after their cursors, all pages together.
    pub async fn msg_fetch_many(
        &self,
        groups: Vec<GroupCursor>,
    ) -> Result<MsgFetchManyOutput, ContextVmError> {
        let mut pages = self.msg_fetch_pages(groups);
        let mut messages = Vec::new();
        while let Some(page) = pages.next_page().await? {
            messages.extend(page);
        }
        Ok(MsgFetchManyOutput { messages })
    }

    pub async fn msg_sub_many(
        &self,
        groups: Vec<GroupCursor>,
    ) -> Result<MessageSubscription, ContextVmError> {
        self.msg_sub_many_opts(groups, false).await
    }

    /// Subscribes to new messages across `groups`, optionally including ephemeral
    /// live signals (`include_live: true`).
    pub async fn msg_sub_many_opts(
        &self,
        groups: Vec<GroupCursor>,
        include_live: bool,
    ) -> Result<MessageSubscription, ContextVmError> {
        if groups.is_empty() {
            return Err(ContextVmError::Protocol(
                "no groups to subscribe to".to_string(),
            ));
        }
        let (records_tx, records) = mpsc::unbounded_channel();
        let mut subscription = MessageSubscription {
            records,
            parts: Vec::new(),
        };
        for part in groups.chunks(self.groups_per_request) {
            // A part that cannot be opened ends the ones already open, as
            // the subscription is dropped on the way out.
            let stream = self
                .ephemeral
                .stream(
                    tools::MSG_SUB_MANY,
                    if include_live {
                        json!({ "groups": part, "include_live": true })
                    } else {
                        json!({ "groups": part })
                    },
                )
                .await?;
            let (mut items, abort) = stream.into_parts();
            subscription.parts.push(abort);
            let records_tx = records_tx.clone();
            tokio::spawn(async move {
                let mut framer = crate::contextvm::records::RecordFramer::default();
                // A chunk is a piece of the stream's text, not a record.
                while let Some(StreamItem::Chunk { data, .. }) = items.recv().await {
                    for value in framer.push(&data) {
                        let record = value.get("result").cloned().unwrap_or(value);
                        match serde_json::from_value::<GroupMessageRecord>(record) {
                            Ok(message) => {
                                if records_tx.send(Some(message)).is_err() {
                                    return;
                                }
                            }
                            Err(err) => tracing::warn!(%err, "malformed msg_sub_many record"),
                        }
                    }
                }
                let _ = records_tx.send(None);
            });
        }
        Ok(subscription)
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
    if let Some(ev_ref) = args.get("kp_ref").and_then(Value::as_str)
        && ev_ref != taken.kp_ref
    {
        return Err("kp_publish kp_ref mismatch".into());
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
    #[test]
    fn a_read_follows_so_many_pages_and_no_page_twice() {
        let mut asked = super::Asked::default();
        for page in 0..super::MOST_PAGES {
            asked
                .note("msg_read", &serde_json::json!({ "after": page }))
                .unwrap();
        }
        let more = asked
            .note("msg_read", &serde_json::json!({ "after": "one more" }))
            .unwrap_err();
        assert!(more.to_string().contains("more than"), "{more}");

        let mut asked = super::Asked::default();
        let request = serde_json::json!({ "after": 7 });
        asked.note("msg_read", &request).unwrap();
        let again = asked.note("msg_read", &request).unwrap_err();
        assert!(again.to_string().contains("repeating"), "{again}");
    }

    use super::*;
    use crate::contextvm::client::ContextVmConfig;
    use crate::contextvm::client::test_support::{FakeCordnServer, InMemoryRelay};
    use crate::nostr::keys::NostrKeys;
    use std::sync::Arc;

    #[tokio::test]
    async fn coordinator_api_routes_stable_and_ephemeral() {
        let relay = Arc::new(InMemoryRelay::new());
        let coord = FakeCordnServer::start(relay.clone());
        let alice_keys = Arc::new(NostrKeys::generate());
        let alice_eph = Arc::new(NostrKeys::generate());
        let api = CordnCoordinatorApi::new(
            ContextVmClient::new(
                coord.keys.public_key_hex(),
                alice_keys.clone(),
                relay.clone(),
                ContextVmConfig::default(),
            ),
            ContextVmClient::new(
                coord.keys.public_key_hex(),
                alice_eph,
                relay.clone(),
                ContextVmConfig::default(),
            ),
        );

        let own_kp = crate::mls::generate_cordn_key_package(alice_keys.public_key_hex(), false)
            .unwrap()
            .kp_bytes
            .clone();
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
            .msg_fetch_many(vec![GroupCursor {
                gid: "g1".into(),
                after: None,
            }])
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
            .kp_bytes
            .clone();
        api.kp_publish("ref-alice", &B64.encode(&as_alice))
            .await
            .unwrap();
        let taken = api.kp_take(mallory.public_key_hex()).await.unwrap();
        let pkg = taken.key_package.unwrap();
        let refused = verify_taken_key_package(&pkg, mallory.public_key_hex()).unwrap_err();
        assert!(
            refused.contains("does not match its publisher"),
            "{refused}"
        );

        // And one that is not a key package at all.
        api.kp_publish("ref-junk", &B64.encode(b"kp-payload-bytes"))
            .await
            .unwrap();
        let taken = api.kp_take(mallory.public_key_hex()).await.unwrap();
        let pkg = taken.key_package.unwrap();
        let refused = verify_taken_key_package(&pkg, mallory.public_key_hex()).unwrap_err();
        assert!(refused.contains("malformed key package"), "{refused}");
    }

    use crate::contextvm::client::test_support::{JoinRecordStored, WelcomeRecordStored};
    use std::sync::atomic::Ordering;

    /// A fake coordinator that gives at most `page` records a page, and an
    /// API on it for a new identity.
    fn paging(page: u64) -> (Arc<FakeCordnServer>, Arc<NostrKeys>, CordnCoordinatorApi) {
        let relay = Arc::new(InMemoryRelay::new());
        let coordinator = FakeCordnServer::start(relay.clone());
        coordinator.page_cap.store(page, Ordering::Relaxed);
        let keys = Arc::new(NostrKeys::generate());
        let api = api_for(keys.clone(), &coordinator, &relay);
        (coordinator, keys, api)
    }

    fn cursors_of(messages: &[GroupMessageRecord]) -> Vec<(String, i64)> {
        messages.iter().map(|m| (m.gid.clone(), m.cursor)).collect()
    }

    #[tokio::test]
    async fn a_backlog_is_read_in_pages_with_the_coordinators_own_continuation() {
        let (coordinator, _, api) = paging(3);
        for _ in 0..5 {
            api.msg_post("a", "AA==").await.unwrap();
        }
        for _ in 0..2 {
            api.msg_post("b", "AA==").await.unwrap();
        }
        let groups = || {
            vec![
                GroupCursor {
                    gid: "a".into(),
                    after: Some(1),
                },
                GroupCursor {
                    gid: "b".into(),
                    after: None,
                },
            ]
        };

        let mut pages = api.msg_fetch_pages(groups());
        let first = pages.next_page().await.unwrap().unwrap();
        assert_eq!(cursors_of(&first).len(), 3);
        // Posted after the read began: it belongs to the next read, not to
        // this one's later pages.
        api.msg_post("b", "AA==").await.unwrap();
        let mut rest = Vec::new();
        while let Some(page) = pages.next_page().await.unwrap() {
            rest.extend(page);
        }
        let all: Vec<(String, i64)> = cursors_of(&first)
            .into_iter()
            .chain(cursors_of(&rest))
            .collect();
        let expected: Vec<(String, i64)> =
            [("a", 2), ("a", 3), ("a", 4), ("a", 5), ("b", 1), ("b", 2)]
                .into_iter()
                .map(|(gid, cursor)| (gid.to_string(), cursor))
                .collect();
        assert_eq!(all, expected);

        let calls = coordinator.calls_to(tools::MSG_FETCH_MANY).await;
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            json!({ "groups": [{ "gid": "a", "after": 1 }, { "gid": "b" }], "limit": PAGE_LIMIT })
        );
        // The second request is the coordinator's `next`, bounds and all.
        assert_eq!(
            calls[1],
            json!({
                "groups": [{ "gid": "a", "after": 4, "before": 6 }, { "gid": "b", "before": 3 }],
                "limit": PAGE_LIMIT
            })
        );

        // All pages together, for callers that want the whole answer.
        let whole = api.msg_fetch_many(groups()).await.unwrap();
        assert_eq!(whole.messages.len(), 7);
    }

    #[tokio::test]
    async fn a_coordinator_without_pages_answers_once_with_everything() {
        let (coordinator, _, api) = paging(0);
        for _ in 0..4 {
            api.msg_post("a", "AA==").await.unwrap();
        }
        let whole = api
            .msg_fetch_many(vec![GroupCursor {
                gid: "a".into(),
                after: None,
            }])
            .await
            .unwrap();
        assert_eq!(whole.messages.len(), 4);
        assert_eq!(coordinator.calls_to(tools::MSG_FETCH_MANY).await.len(), 1);
    }

    #[tokio::test]
    async fn a_continuation_that_repeats_is_refused() {
        let (coordinator, _, api) = paging(2);
        coordinator.repeat_pages.store(true, Ordering::Relaxed);
        api.msg_post("a", "AA==").await.unwrap();
        let refused = api
            .msg_fetch_many(vec![GroupCursor {
                gid: "a".into(),
                after: None,
            }])
            .await
            .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("repeating msg_fetch_many continuation"),
            "{refused}"
        );
        assert_eq!(coordinator.calls_to(tools::MSG_FETCH_MANY).await.len(), 1);
    }

    #[tokio::test]
    async fn welcomes_and_join_requests_are_read_to_the_last_page() {
        let (coordinator, keys, api) = paging(2);
        for n in 0..5 {
            coordinator.welcomes.lock().await.push(WelcomeRecordStored {
                target_pk: keys.public_key_hex().to_string(),
                kp_ref: format!("ref-{n}"),
                welcome_64: "AA==".into(),
                at: n,
                after: None,
            });
        }
        let welcomes = api.welcome_take(vec![]).await.unwrap().welcomes;
        let refs: Vec<&str> = welcomes.iter().map(|w| w.kp_ref.as_str()).collect();
        assert_eq!(refs, ["ref-0", "ref-1", "ref-2", "ref-3", "ref-4"]);
        assert_eq!(coordinator.calls_to(tools::WELCOME_TAKE).await.len(), 3);

        for (gid, pk) in [
            ("a", "p1"),
            ("b", "p2"),
            ("a", "p3"),
            ("a", "p4"),
            ("b", "p5"),
        ] {
            coordinator.joins.lock().await.push(JoinRecordStored {
                gid: gid.into(),
                pk: pk.into(),
                kp_ref: String::new(),
                at: 1,
            });
        }
        let requests = api
            .join_request_take_many(vec!["a".into(), "b".into()], vec![])
            .await
            .unwrap()
            .requests;
        let who: Vec<&str> = requests.iter().map(|r| r.pk.as_str()).collect();
        assert_eq!(who, ["p1", "p3", "p4", "p2", "p5"]);
        let calls = coordinator.calls_to(tools::JOIN_REQUEST_TAKE_MANY).await;
        assert_eq!(calls.len(), 3);
        // Each group keeps its own place: "b" was not reached by page one.
        assert_eq!(
            calls[1]["groups"],
            json!([{ "gid": "a", "cursor": "at:2" }, { "gid": "b", "cursor": "at:0" }])
        );
    }

    #[tokio::test]
    async fn more_acknowledgements_than_one_request_takes_go_in_parts() {
        let (coordinator, keys, api) = paging(500);
        coordinator.welcomes.lock().await.push(WelcomeRecordStored {
            target_pk: keys.public_key_hex().to_string(),
            kp_ref: "kept".into(),
            welcome_64: "AA==".into(),
            at: 7,
            after: None,
        });
        let consumed: Vec<ConsumedWelcome> = (0..1203)
            .map(|n| ConsumedWelcome {
                kp_ref: format!("old-{n}"),
                at: n,
            })
            .collect();
        // The one welcome not acknowledged is still returned, once, though
        // the two leading requests each read and dropped it.
        let welcomes = api.welcome_take(consumed).await.unwrap().welcomes;
        assert_eq!(welcomes.len(), 1);
        assert_eq!(welcomes[0].kp_ref, "kept");

        let calls = coordinator.calls_to(tools::WELCOME_TAKE).await;
        let shape: Vec<(usize, u64)> = calls
            .iter()
            .map(|call| {
                (
                    call["consumed"].as_array().map_or(0, Vec::len),
                    call["limit"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(shape, [(500, 1), (500, 1), (203, PAGE_LIMIT as u64)]);
        assert_eq!(calls[1]["consumed"][0]["kp_ref"], "old-500");

        // Join requests the same way, each part naming the groups.
        let consumed: Vec<ConsumedJoinRequest> = (0..501)
            .map(|n| ConsumedJoinRequest {
                gid: "a".into(),
                pk: format!("p{n}"),
                at: n,
            })
            .collect();
        api.join_request_take_many(vec!["a".into()], consumed)
            .await
            .unwrap();
        let calls = coordinator.calls_to(tools::JOIN_REQUEST_TAKE_MANY).await;
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["groups"], json!([{ "gid": "a" }]));
        assert_eq!(calls[0]["consumed"].as_array().unwrap().len(), 500);
        assert_eq!(calls[1]["consumed"].as_array().unwrap().len(), 1);
    }

    const FIVE: [&str; 5] = ["a", "b", "c", "d", "e"];

    fn five_groups() -> Vec<GroupCursor> {
        FIVE.iter()
            .map(|gid| GroupCursor {
                gid: gid.to_string(),
                after: None,
            })
            .collect()
    }

    fn groups_named(calls: &[Value]) -> Vec<usize> {
        calls
            .iter()
            .map(|call| call["groups"].as_array().map_or(0, Vec::len))
            .collect()
    }

    #[tokio::test]
    async fn more_groups_than_a_request_may_name_are_asked_for_in_parts() {
        let (coordinator, _, mut api) = paging(500);
        coordinator.max_groups.store(2, Ordering::Relaxed);
        for gid in FIVE {
            api.msg_post(gid, "AA==").await.unwrap();
        }

        // In one request, as it used to be sent, the coordinator refuses
        // all five, and nothing of any group is read.
        api.groups_per_request = 5;
        let refused = api.msg_fetch_many(five_groups()).await.unwrap_err();
        assert!(refused.to_string().contains("Too many groups"), "{refused}");

        api.groups_per_request = 2;
        let messages = api.msg_fetch_many(five_groups()).await.unwrap().messages;
        let read: Vec<&str> = messages.iter().map(|m| m.gid.as_str()).collect();
        assert_eq!(read, FIVE);
        let calls = coordinator.calls_to(tools::MSG_FETCH_MANY).await;
        assert_eq!(groups_named(&calls), [5, 2, 2, 1]);

        // Join requests the same way. An acknowledgement goes with the part
        // that names its group, and one for a group not asked about is
        // still sent.
        for (gid, pk) in [("a", "p1"), ("c", "p2"), ("e", "p3"), ("d", "gone")] {
            coordinator.joins.lock().await.push(JoinRecordStored {
                gid: gid.into(),
                pk: pk.into(),
                kp_ref: String::new(),
                at: 1,
            });
        }
        let acknowledged = |gid: &str, pk: &str| ConsumedJoinRequest {
            gid: gid.into(),
            pk: pk.into(),
            at: 1,
        };
        let requests = api
            .join_request_take_many(
                FIVE.iter().map(|gid| gid.to_string()).collect(),
                vec![acknowledged("zz", "nobody"), acknowledged("d", "gone")],
            )
            .await
            .unwrap()
            .requests;
        let who: Vec<&str> = requests.iter().map(|r| r.pk.as_str()).collect();
        assert_eq!(who, ["p1", "p2", "p3"]);
        let calls = coordinator.calls_to(tools::JOIN_REQUEST_TAKE_MANY).await;
        assert_eq!(groups_named(&calls), [2, 2, 1]);
        let acks = |call: &Value| -> Vec<String> {
            call["consumed"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|ack| ack["gid"].as_str().unwrap_or_default().to_string())
                .collect()
        };
        assert_eq!(acks(&calls[0]), Vec::<String>::new());
        assert_eq!(acks(&calls[1]), ["d"]);
        assert_eq!(acks(&calls[2]), ["zz"]);
    }

    /// The subscription's next message, or `None` if it ended.
    async fn soon(subscription: &mut MessageSubscription) -> Option<GroupMessageRecord> {
        tokio::time::timeout(std::time::Duration::from_secs(10), subscription.next())
            .await
            .expect("the subscription said nothing for ten seconds")
    }

    #[tokio::test]
    async fn a_subscription_to_more_groups_than_a_request_may_name_hears_them_all() {
        let (coordinator, _, mut api) = paging(500);
        coordinator.max_groups.store(2, Ordering::Relaxed);
        for gid in FIVE {
            api.msg_post(gid, "AA==").await.unwrap();
        }
        // In one request it is refused, and the subscription ends at once.
        api.groups_per_request = 5;
        let mut refused = api.msg_sub_many(five_groups()).await.unwrap();
        assert!(soon(&mut refused).await.is_none());

        api.groups_per_request = 2;
        let mut subscription = api.msg_sub_many(five_groups()).await.unwrap();
        let mut heard = Vec::new();
        for _ in FIVE {
            heard.push(soon(&mut subscription).await.unwrap().gid);
        }
        heard.sort();
        assert_eq!(heard, FIVE);
        let calls = coordinator.calls_to(tools::MSG_SUB_MANY).await;
        assert_eq!(groups_named(&calls), [5, 2, 2, 1]);

        // And what is posted afterwards, in a group of the last part.
        api.msg_post("e", "AA==").await.unwrap();
        let live = soon(&mut subscription).await.unwrap();
        assert_eq!((live.gid.as_str(), live.cursor), ("e", 2));

        // No groups is not a subscription that waits for ever.
        assert!(api.msg_sub_many(Vec::new()).await.is_err());
    }

    #[test]
    fn group_message_record_live_detection() {
        let durable = serde_json::from_value::<GroupMessageRecord>(json!({
            "cursor": 42,
            "gid": "g1",
            "msg_64": "AA==",
            "at": 1000,
        }))
        .unwrap();
        assert!(!durable.is_live());
        assert_eq!(durable.cursor, 42);

        let live_explicit = serde_json::from_value::<GroupMessageRecord>(json!({
            "cursor": 0,
            "gid": "g1",
            "msg_64": "AA==",
            "at": 1001,
            "live": true,
        }))
        .unwrap();
        assert!(live_explicit.is_live());

        let live_omitted_cursor = serde_json::from_value::<GroupMessageRecord>(json!({
            "gid": "g1",
            "msg_64": "AA==",
            "at": 1002,
        }))
        .unwrap();
        assert!(live_omitted_cursor.is_live());
        assert_eq!(live_omitted_cursor.cursor, 0);
    }
}
