//! NIP-22 reply, reaction, edit, delete, pin, and mention tag builders/parsers (`References.kt`).

use crate::chat::kinds::{
    KIND_DELETION, KIND_EDIT, KIND_PIN, KIND_REACTION, KIND_TEXT, KIND_THREAD_REPLY,
};
use crate::chat::mentions;
use crate::codec::imeta::{EmojiMedia, EmojiReference, custom_emoji_name};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageTarget {
    pub id: String,
    pub pubkey: String,
    pub kind: i32,
    pub tags: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinOp {
    Add,
    Remove,
}

impl PinOp {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Remove => "remove",
        }
    }

    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "add" => Some(Self::Add),
            "remove" => Some(Self::Remove),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRef {
    pub root_id: String,
    pub root_pubkey: String,
    pub root_kind: i32,
    pub parent_id: String,
    pub parent_pubkey: String,
    pub parent_kind: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReactionRef {
    pub target_id: String,
    pub target_pubkey: String,
    pub target_kind: i32,
    pub reaction: String,
    pub custom: Option<EmojiReference>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditRef {
    pub target_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteRef {
    pub target_id: String,
    pub target_kind: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinRef {
    pub target_id: String,
    pub op: PinOp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundShape {
    pub kind: i32,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

fn find_tag<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a [String]> {
    tags.iter()
        .find(|t| t.first().map(String::as_str) == Some(name))
        .map(Vec::as_slice)
}

pub fn reply_tags(target: &MessageTarget) -> Vec<Vec<String>> {
    let root_e = find_tag(&target.tags, "E");
    let root_k = find_tag(&target.tags, "K");
    let root_p = find_tag(&target.tags, "P");
    let root_id = root_e
        .and_then(|t| t.get(1))
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| target.id.clone());
    let root_pk = root_p
        .and_then(|t| t.get(1))
        .filter(|s| !s.is_empty())
        .or_else(|| root_e.and_then(|t| t.get(3)).filter(|s| !s.is_empty()))
        .cloned()
        .unwrap_or_else(|| target.pubkey.clone());
    let root_kind = root_k
        .and_then(|t| t.get(1))
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| target.kind.to_string());
    vec![
        vec!["E".into(), root_id, "".into(), root_pk.clone()],
        vec!["K".into(), root_kind],
        vec!["P".into(), root_pk],
        vec![
            "e".into(),
            target.id.clone(),
            "".into(),
            target.pubkey.clone(),
        ],
        vec!["k".into(), target.kind.to_string()],
        vec!["p".into(), target.pubkey.clone()],
    ]
}

pub fn reaction_tags(target: &MessageTarget) -> Vec<Vec<String>> {
    vec![
        vec![
            "e".into(),
            target.id.clone(),
            "".into(),
            target.pubkey.clone(),
        ],
        vec!["p".into(), target.pubkey.clone()],
        vec!["k".into(), target.kind.to_string()],
    ]
}

pub fn edit_tags(target: &MessageTarget, extra: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let mut tags = vec![
        vec![
            "e".into(),
            target.id.clone(),
            "".into(),
            target.pubkey.clone(),
        ],
        vec!["p".into(), target.pubkey.clone()],
        vec!["k".into(), target.kind.to_string()],
    ];
    tags.extend(extra);
    tags
}

pub fn delete_tags(target: &MessageTarget) -> Vec<Vec<String>> {
    vec![
        vec![
            "e".into(),
            target.id.clone(),
            "".into(),
            target.pubkey.clone(),
        ],
        vec!["k".into(), target.kind.to_string()],
    ]
}

pub fn pin_tags(target: &MessageTarget, op: PinOp) -> Vec<Vec<String>> {
    vec![
        vec![
            "e".into(),
            target.id.clone(),
            "".into(),
            target.pubkey.clone(),
        ],
        vec!["p".into(), target.pubkey.clone()],
        vec!["k".into(), target.kind.to_string()],
        vec!["op".into(), op.wire().into()],
    ]
}

pub fn mention_tags(pubkeys: &[String]) -> Vec<Vec<String>> {
    let mut seen = HashSet::new();
    pubkeys
        .iter()
        .filter(|pk| seen.insert(pk.as_str()))
        .map(|pk| vec!["p".into(), pk.clone()])
        .collect()
}

pub fn text_outbound(
    content: &str,
    reply_to: Option<&MessageTarget>,
    extra_tags: Vec<Vec<String>>,
) -> OutboundShape {
    let body = content.trim().to_string();
    let mut tags = reply_to.map(reply_tags).unwrap_or_default();
    let body_mentions = mention_tags(&mentions::pubkeys_in(&body));
    tags.extend(body_mentions);
    tags.extend(extra_tags);
    OutboundShape {
        kind: if reply_to.is_some() {
            KIND_THREAD_REPLY
        } else {
            KIND_TEXT
        },
        content: body,
        tags,
    }
}

pub fn parse_thread(tags: &[Vec<String>]) -> Option<ThreadRef> {
    let re = find_tag(tags, "E")?;
    let rk: i32 = find_tag(tags, "K")?.get(1)?.parse().ok()?;
    let pe = find_tag(tags, "e")?;
    let pk: i32 = find_tag(tags, "k")?.get(1)?.parse().ok()?;
    let root_id = re.get(1).filter(|s| !s.is_empty())?.clone();
    let parent_id = pe.get(1).filter(|s| !s.is_empty())?.clone();
    let root_pubkey = find_tag(tags, "P")
        .and_then(|t| t.get(1))
        .or_else(|| re.get(3))
        .filter(|s| !s.is_empty())?
        .clone();
    let parent_pubkey = find_tag(tags, "p")
        .and_then(|t| t.get(1))
        .or_else(|| pe.get(3))
        .filter(|s| !s.is_empty())?
        .clone();
    Some(ThreadRef {
        root_id,
        root_pubkey,
        root_kind: rk,
        parent_id,
        parent_pubkey,
        parent_kind: pk,
    })
}

pub fn parse_reaction(kind: i32, content: &str, tags: &[Vec<String>]) -> Option<ReactionRef> {
    if kind != KIND_REACTION {
        return None;
    }
    let e = find_tag(tags, "e")?
        .get(1)
        .filter(|s| !s.is_empty())?
        .clone();
    let p = find_tag(tags, "p")?
        .get(1)
        .filter(|s| !s.is_empty())?
        .clone();
    let k: i32 = find_tag(tags, "k")?.get(1)?.parse().ok()?;
    let r = content.trim();
    if r.is_empty() {
        return None;
    }
    let custom = custom_emoji_name(r).and_then(|name| EmojiMedia::find(tags).remove(name));
    Some(ReactionRef {
        target_id: e,
        target_pubkey: p,
        target_kind: k,
        reaction: r.to_string(),
        custom,
    })
}

pub fn parse_edit(kind: i32, content: &str, tags: &[Vec<String>]) -> Option<EditRef> {
    if kind != KIND_EDIT || content.trim().is_empty() {
        return None;
    }
    let target_id = find_tag(tags, "e")?
        .get(1)
        .filter(|s| !s.is_empty())?
        .clone();
    Some(EditRef { target_id })
}

pub fn parse_delete(kind: i32, tags: &[Vec<String>]) -> Option<DeleteRef> {
    if kind != KIND_DELETION {
        return None;
    }
    let target_id = find_tag(tags, "e")?
        .get(1)
        .filter(|s| !s.is_empty())?
        .clone();
    let target_kind: i32 = find_tag(tags, "k")?.get(1)?.parse().ok()?;
    Some(DeleteRef {
        target_id,
        target_kind,
    })
}

pub fn parse_pin(kind: i32, tags: &[Vec<String>]) -> Option<PinRef> {
    if kind != KIND_PIN {
        return None;
    }
    let target_id = find_tag(tags, "e")?
        .get(1)
        .filter(|s| !s.is_empty())?
        .clone();
    let op = PinOp::from_wire(find_tag(tags, "op")?.get(1)?)?;
    Some(PinRef { target_id, op })
}

pub fn parse_mentions(tags: &[Vec<String>], content: &str) -> Vec<String> {
    let tagged: Vec<String> = tags
        .iter()
        .filter(|t| t.len() >= 2 && t[0] == "p")
        .map(|t| t[1].clone())
        .collect();
    if tagged.is_empty() {
        return Vec::new();
    }
    let mut answered = HashSet::new();
    if let Some(p) = find_tag(tags, "P")
        .and_then(|t| t.get(1))
        .filter(|s| !s.is_empty())
    {
        answered.insert(p.as_str());
    }
    if let Some(p) = find_tag(tags, "E")
        .and_then(|t| t.get(3))
        .filter(|s| !s.is_empty())
    {
        answered.insert(p.as_str());
    }
    if let Some(p) = find_tag(tags, "e")
        .and_then(|t| t.get(3))
        .filter(|s| !s.is_empty())
    {
        answered.insert(p.as_str());
    }
    let named: HashSet<String> = if answered.is_empty() {
        HashSet::new()
    } else {
        mentions::pubkeys_in(content).into_iter().collect()
    };
    let mut seen = HashSet::new();
    tagged
        .into_iter()
        .filter(|pk| {
            (!answered.contains(pk.as_str()) || named.contains(pk)) && seen.insert(pk.clone())
        })
        .collect()
}
