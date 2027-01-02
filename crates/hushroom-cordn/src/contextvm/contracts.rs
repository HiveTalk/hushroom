//! JSON-RPC 2.0 envelopes and Cordn coordinator typed tool contracts (`CordnContracts.kt`).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub mod tools {
    pub const KP_PUBLISH: &str = "kp_publish";
    pub const KP_LIST: &str = "kp_list";
    pub const KP_TAKE: &str = "kp_take";
    pub const KP_REMOVE: &str = "kp_remove";
    pub const WELCOME_STORE: &str = "welcome_store";
    pub const WELCOME_TAKE: &str = "welcome_take";
    pub const JOIN_REQUEST_STORE: &str = "join_request_store";
    pub const JOIN_REQUEST_TAKE_MANY: &str = "join_request_take_many";
    pub const MSG_POST: &str = "msg_post";
    pub const MSG_POST_LIVE: &str = "msg_post_live";
    pub const MSG_POST_LIVE_MANY: &str = "msg_post_live_many";
    pub const MSG_FETCH_MANY: &str = "msg_fetch_many";
    pub const MSG_SUB_MANY: &str = "msg_sub_many";
}

pub fn jsonrpc_tools_call(
    id: &str,
    tool: &str,
    arguments: Value,
    progress_token: Option<&str>,
) -> String {
    let params = match progress_token {
        Some(tok) => json!({
            "name": tool,
            "arguments": arguments,
            "_meta": { "progressToken": tok }
        }),
        None => json!({
            "name": tool,
            "arguments": arguments,
        }),
    };
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": params,
    })
    .to_string()
}

pub fn jsonrpc_progress_notification(params: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/progress",
        "params": params,
    })
    .to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpPublishInput {
    pub kp_ref: String,
    pub kp_64: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpPublishOutput {
    pub kp_ref: String,
    pub last_resort: bool,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyPackageMeta {
    pub pk: String,
    pub kp_ref: String,
    pub last_resort: bool,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpListOutput {
    #[serde(rename = "keyPackages")]
    pub key_packages: Vec<KeyPackageMeta>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpTakeInput {
    pub id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TakenKeyPackage {
    pub pk: String,
    pub kp_ref: String,
    pub last_resort: bool,
    pub at: i64,
    pub event: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpTakeOutput {
    #[serde(rename = "keyPackage")]
    pub key_package: Option<TakenKeyPackage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpRemoveInput {
    pub kp_refs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KpRemoveOutput {
    pub kp_refs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WelcomeStoreInput {
    pub target_pk: String,
    pub kp_ref: String,
    pub welcome_64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WelcomeStoreOutput {
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsumedWelcome {
    pub kp_ref: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WelcomeTakeInput {
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub consumed: Vec<ConsumedWelcome>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WelcomeRecord {
    pub kp_ref: String,
    pub welcome_64: String,
    pub at: i64,
    pub after: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WelcomeTakeOutput {
    pub welcomes: Vec<WelcomeRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestStoreInput {
    pub gid: String,
    pub kp_ref: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestStoreOutput {
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupIdRef {
    pub gid: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsumedJoinRequest {
    pub gid: String,
    pub pk: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestTakeManyInput {
    pub groups: Vec<GroupIdRef>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub consumed: Vec<ConsumedJoinRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestRecord {
    pub gid: String,
    pub pk: String,
    pub kp_ref: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestTakeManyOutput {
    pub requests: Vec<JoinRequestRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostInput {
    pub gid: String,
    pub msg_64: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostOutput {
    pub cursor: i64,
    pub gid: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostLiveInput {
    pub gid: String,
    pub msg_64: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostLiveOutput {
    pub gid: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostLiveManyInput {
    pub messages: Vec<MsgPostLiveInput>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgPostLiveManyOutput {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupCursor {
    pub gid: String,
    /// Must be omitted when `None` (coordinator rejects `after: 0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgFetchManyInput {
    pub groups: Vec<GroupCursor>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupMessageRecord {
    #[serde(default)]
    pub cursor: i64,
    pub gid: String,
    pub msg_64: String,
    pub at: i64,
    #[serde(default)]
    pub live: bool,
}

impl GroupMessageRecord {
    /// Whether this record is an ephemeral live signal (e.g. typing or presence,
    /// having no durable cursor or explicitly marked live).
    pub fn is_live(&self) -> bool {
        self.live || self.cursor == 0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgFetchManyOutput {
    pub messages: Vec<GroupMessageRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsgSubManyOutput {
    pub subscribed: Option<bool>,
    pub groups: Option<Vec<String>>,
}
