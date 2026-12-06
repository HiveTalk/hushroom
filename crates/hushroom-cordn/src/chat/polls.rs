//! NIP-88-style polls carried inside Cordn MLS envelopes (`Polls.kt`).

use crate::chat::annotations::ChatMessageLike;
use crate::chat::kinds::{KIND_POLL, KIND_POLL_RESPONSE};
use crate::chat::references::MessageTarget;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const MIN_OPTIONS: usize = 2;
pub const MAX_OPTIONS: usize = 10;
pub const MAX_QUESTION_BYTES: usize = 1024;
pub const MAX_OPTION_BYTES: usize = 256;
pub const MAX_OPTION_ID_BYTES: usize = 64;
pub const MAX_LIFETIME_SECONDS: i64 = 30 * 24 * 60 * 60;
pub const MAX_TAGS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PollType {
    SingleChoice,
    MultipleChoice,
}

impl PollType {
    pub fn wire(self) -> &'static str {
        match self {
            Self::SingleChoice => "singlechoice",
            Self::MultipleChoice => "multiplechoice",
        }
    }

    pub fn from_wire(s: &str) -> Option<Self> {
        match s {
            "singlechoice" => Some(Self::SingleChoice),
            "multiplechoice" => Some(Self::MultipleChoice),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollDefinition {
    pub question: String,
    pub options: Vec<PollOption>,
    pub poll_type: PollType,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollDraft {
    pub question: String,
    pub option_labels: Vec<String>,
    pub poll_type: PollType,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollResponseRef {
    pub target_id: String,
    pub option_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollVote {
    pub voter: String,
    pub option_ids: Vec<String>,
    pub voted_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollOptionResult {
    pub id: String,
    pub label: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollTally {
    pub definition: PollDefinition,
    pub options: Vec<PollOptionResult>,
    pub participants: usize,
    pub selection: Vec<String>,
    pub votes: Vec<PollVote>,
    pub open: bool,
}

fn is_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn has_control_chars(s: &str) -> bool {
    s.chars().any(|c| {
        let code = c as u32;
        code <= 0x1f || (0x7f..=0x9f).contains(&code)
    })
}

fn is_valid_display_text(value: &str, max_bytes: usize) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed == value
        && value.len() <= max_bytes
        && !has_control_chars(value)
        && !value.chars().any(is_bidi)
}

fn is_valid_option_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_OPTION_ID_BYTES
        && value.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn validate_draft(draft: &PollDraft, now_seconds: i64) -> Option<String> {
    if !is_valid_display_text(&draft.question, MAX_QUESTION_BYTES) {
        return Some("Question is required (max 1024 bytes, no control characters)".into());
    }
    if draft.option_labels.len() < MIN_OPTIONS || draft.option_labels.len() > MAX_OPTIONS {
        return Some(format!(
            "Polls need between {MIN_OPTIONS} and {MAX_OPTIONS} options"
        ));
    }
    if draft
        .option_labels
        .iter()
        .any(|o| !is_valid_display_text(o, MAX_OPTION_BYTES))
    {
        return Some("Options cannot be empty (max 256 bytes, no control characters)".into());
    }
    if let Some(ends_at) = draft.ends_at {
        let lifetime = ends_at - now_seconds;
        if lifetime <= 0 || lifetime > MAX_LIFETIME_SECONDS {
            return Some("End time must be in the future and at most 30 days away".into());
        }
    }
    None
}

fn is_valid_selection_shape(option_ids: &[String], max: usize) -> bool {
    if option_ids.is_empty() || option_ids.len() > max {
        return false;
    }
    let uniq: HashSet<&str> = option_ids.iter().map(String::as_str).collect();
    uniq.len() == option_ids.len() && option_ids.iter().all(|id| is_valid_option_id(id))
}

pub fn poll_tags(draft: &PollDraft, now_seconds: i64) -> Result<Vec<Vec<String>>, String> {
    if let Some(err) = validate_draft(draft, now_seconds) {
        return Err(err);
    }
    let mut tags: Vec<Vec<String>> = draft
        .option_labels
        .iter()
        .enumerate()
        .map(|(i, label)| vec!["option".into(), i.to_string(), label.clone()])
        .collect();
    tags.push(vec!["polltype".into(), draft.poll_type.wire().into()]);
    if let Some(ends_at) = draft.ends_at {
        tags.push(vec!["endsAt".into(), ends_at.to_string()]);
    }
    tags.push(vec!["alt".into(), format!("Poll: {}", draft.question)]);
    Ok(tags)
}

pub fn response_tags(
    target: &MessageTarget,
    option_ids: &[String],
) -> Result<Vec<Vec<String>>, String> {
    if !is_valid_selection_shape(option_ids, MAX_OPTIONS) {
        return Err("Invalid poll selection".into());
    }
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
    for id in option_ids {
        tags.push(vec!["response".into(), id.clone()]);
    }
    tags.push(vec!["alt".into(), "Poll vote".into()]);
    Ok(tags)
}

pub fn describe_vote(definition: Option<&PollDefinition>, option_ids: &[String]) -> String {
    let labels: Vec<&str> = option_ids
        .iter()
        .filter_map(|id| {
            definition
                .and_then(|d| d.options.iter().find(|o| &o.id == id))
                .map(|o| o.label.as_str())
        })
        .collect();
    if labels.is_empty() {
        "Voted".to_string()
    } else {
        format!("Voted: {}", labels.join(", "))
    }
}

pub fn parse_definition(kind: i32, content: &str, tags: &[Vec<String>]) -> Option<PollDefinition> {
    if kind != KIND_POLL || tags.len() > MAX_TAGS {
        return None;
    }
    let mut options = Vec::new();
    let mut poll_type = None;
    let mut ends_at = None;
    for tag in tags {
        match tag.first().map(String::as_str) {
            Some("option") => {
                if tag.len() != 3
                    || !is_valid_option_id(&tag[1])
                    || !is_valid_display_text(&tag[2], MAX_OPTION_BYTES)
                {
                    return None;
                }
                options.push(PollOption {
                    id: tag[1].clone(),
                    label: tag[2].clone(),
                });
            }
            Some("polltype") => {
                if tag.len() != 2 || poll_type.is_some() {
                    return None;
                }
                poll_type = Some(PollType::from_wire(&tag[1])?);
            }
            Some("endsAt") => {
                if tag.len() != 2 || ends_at.is_some() {
                    return None;
                }
                let ts: i64 = tag[1].parse().ok()?;
                if ts <= 0 {
                    return None;
                }
                ends_at = Some(ts);
            }
            _ => {}
        }
    }
    if options.len() < MIN_OPTIONS || options.len() > MAX_OPTIONS {
        return None;
    }
    let unique_ids: HashSet<&str> = options.iter().map(|o| o.id.as_str()).collect();
    if unique_ids.len() != options.len() {
        return None;
    }
    if !is_valid_display_text(content, MAX_QUESTION_BYTES) {
        return None;
    }
    Some(PollDefinition {
        question: content.to_string(),
        options,
        poll_type: poll_type.unwrap_or(PollType::SingleChoice),
        ends_at,
    })
}

pub fn parse_response(kind: i32, tags: &[Vec<String>]) -> Option<PollResponseRef> {
    if kind != KIND_POLL_RESPONSE || tags.len() > MAX_TAGS {
        return None;
    }
    let target_id = tags
        .iter()
        .find(|t| t.first().map(String::as_str) == Some("e"))
        .and_then(|t| t.get(1))
        .filter(|s| !s.is_empty())?
        .clone();
    let option_ids: Vec<String> = tags
        .iter()
        .filter(|t| t.first().map(String::as_str) == Some("response"))
        .map(|t| t.get(1).cloned().unwrap_or_default())
        .collect();
    if !is_valid_selection_shape(&option_ids, MAX_OPTIONS) {
        return None;
    }
    Some(PollResponseRef {
        target_id,
        option_ids,
    })
}

fn is_valid_selection(def: &PollDefinition, option_ids: &[String]) -> bool {
    if def.poll_type == PollType::SingleChoice && option_ids.len() != 1 {
        return false;
    }
    let known: HashSet<&str> = def.options.iter().map(|o| o.id.as_str()).collect();
    option_ids.iter().all(|id| known.contains(id.as_str()))
}

pub fn build_tallies<M: ChatMessageLike>(
    messages: &[M],
    my_pubkey: &str,
    now_seconds: i64,
) -> BTreeMap<String, PollTally> {
    let mut polls: BTreeMap<String, (&M, PollDefinition)> = BTreeMap::new();
    for m in messages {
        if let Some(def) = parse_definition(m.kind(), m.content(), m.tags()) {
            polls.insert(m.id().to_string(), (m, def));
        }
    }
    if polls.is_empty() {
        return BTreeMap::new();
    }

    let mut effective: HashMap<String, HashMap<String, (&M, PollResponseRef)>> = HashMap::new();
    for m in messages {
        let Some(resp) = parse_response(m.kind(), m.tags()) else {
            continue;
        };
        let Some((poll, def)) = polls.get(&resp.target_id) else {
            continue;
        };
        if m.at_ms() < poll.at_ms() {
            continue;
        }
        if let Some(ends_at) = def.ends_at
            && m.at_ms() / 1000 > ends_at
        {
            continue;
        }
        if !is_valid_selection(def, &resp.option_ids) {
            continue;
        }
        let voter = m.sender().to_ascii_lowercase();
        if voter.len() != 64 {
            continue;
        }
        let votes = effective.entry(resp.target_id.clone()).or_default();
        let replace = match votes.get(&voter) {
            None => true,
            Some((cur, _)) => {
                m.at_ms() > cur.at_ms() || (m.at_ms() == cur.at_ms() && m.cursor() > cur.cursor())
            }
        };
        if replace {
            votes.insert(voter, (m, resp));
        }
    }

    let me = my_pubkey.to_ascii_lowercase();
    polls
        .into_iter()
        .map(|(id, (_, def))| {
            let mut votes: Vec<PollVote> = effective
                .get(&id)
                .map(|m| {
                    m.iter()
                        .map(|(voter, (msg, r))| PollVote {
                            voter: voter.clone(),
                            option_ids: r.option_ids.clone(),
                            voted_at: msg.at_ms(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            votes.sort_by(|a, b| a.voted_at.cmp(&b.voted_at).then(a.voter.cmp(&b.voter)));

            let selection = effective
                .get(&id)
                .and_then(|m| m.get(&me))
                .map(|(_, r)| r.option_ids.clone())
                .unwrap_or_default();
            let options = def
                .options
                .iter()
                .map(|opt| PollOptionResult {
                    id: opt.id.clone(),
                    label: opt.label.clone(),
                    count: votes
                        .iter()
                        .filter(|v| v.option_ids.contains(&opt.id))
                        .count(),
                })
                .collect();
            let open = def.ends_at.is_none_or(|e| now_seconds < e);
            (
                id,
                PollTally {
                    definition: def,
                    options,
                    participants: votes.len(),
                    selection,
                    votes,
                    open,
                },
            )
        })
        .collect()
}
