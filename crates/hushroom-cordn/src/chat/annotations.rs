//! Group annotation fold (deletes, reactions + withdrawal, edits, pins) matching `AnnotationIndex.kt`.

use crate::chat::references::{PinOp, parse_delete, parse_edit, parse_pin, parse_reaction};
use crate::codec::imeta::EmojiReference;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub trait ChatMessageLike {
    fn id(&self) -> &str;
    fn sender(&self) -> &str;
    fn kind(&self) -> i32;
    fn content(&self) -> &str;
    fn tags(&self) -> &[Vec<String>];
    fn created_at(&self) -> i64;
    fn at_ms(&self) -> i64;
    fn cursor(&self) -> i64;
    fn media_key(&self) -> Option<&[u8]> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReactionEntry {
    pub emoji: String,
    pub authors: BTreeSet<String>,
    pub custom: Option<EmojiReference>,
    pub key: Option<Vec<u8>>,
    pub event_ids: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinEntry {
    pub target_id: String,
    pub op: PinOp,
    pub pinned_by: String,
    pub pinned_at: i64,
    pub cursor: i64,
}

#[derive(Clone, Debug)]
pub struct AnnotationIndex {
    pub reactions: HashMap<String, Vec<ReactionEntry>>,
    pub edits: HashMap<String, (String, i64)>,
    pub deleted: HashSet<String>,
    pub pins: HashMap<String, PinEntry>,
}

impl AnnotationIndex {
    pub fn build<M: ChatMessageLike>(messages: &[M]) -> Self {
        let by_id: HashMap<&str, &M> = messages.iter().map(|m| (m.id(), m)).collect();
        let mut deleted = HashSet::new();
        for m in messages {
            let Some(d) = parse_delete(m.kind(), m.tags()) else {
                continue;
            };
            let Some(original) = by_id.get(d.target_id.as_str()) else {
                continue;
            };
            if d.target_kind != original.kind() {
                continue;
            }
            if !original.sender().eq_ignore_ascii_case(m.sender()) {
                continue;
            }
            deleted.insert(d.target_id);
        }

        let mut reaction_order: HashMap<String, Vec<String>> = HashMap::new();
        let mut reaction_authors: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
        let mut reaction_ids: HashMap<(String, String), BTreeMap<String, String>> = HashMap::new();
        let mut reaction_art: HashMap<(String, String), (EmojiReference, Vec<u8>)> = HashMap::new();

        for m in messages {
            if deleted.contains(m.id()) {
                continue;
            }
            let Some(r) = parse_reaction(m.kind(), m.content(), m.tags()) else {
                continue;
            };
            let sender = m.sender().to_ascii_lowercase();
            if sender.len() != 64 {
                continue;
            }
            let key = (r.target_id.clone(), r.reaction.clone());
            if !reaction_authors.contains_key(&key) {
                reaction_order
                    .entry(r.target_id.clone())
                    .or_default()
                    .push(r.reaction.clone());
            }
            reaction_authors
                .entry(key.clone())
                .or_default()
                .insert(sender.clone());
            reaction_ids
                .entry(key.clone())
                .or_default()
                .insert(sender, m.id().to_string());
            if let (Some(art), Some(mk)) = (r.custom, m.media_key()) {
                reaction_art
                    .entry(key)
                    .or_insert_with(|| (art, mk.to_vec()));
            }
        }

        let mut reactions: HashMap<String, Vec<ReactionEntry>> = HashMap::new();
        for (target, emojis) in reaction_order {
            let entries = emojis
                .into_iter()
                .filter_map(|emoji| {
                    let key = (target.clone(), emoji.clone());
                    let authors = reaction_authors.remove(&key)?;
                    if authors.is_empty() {
                        return None;
                    }
                    let event_ids = reaction_ids.remove(&key).unwrap_or_default();
                    let (custom, media_key) = match reaction_art.remove(&key) {
                        Some((c, k)) => (Some(c), Some(k)),
                        None => (None, None),
                    };
                    Some(ReactionEntry {
                        emoji,
                        authors,
                        custom,
                        key: media_key,
                        event_ids,
                    })
                })
                .collect();
            reactions.insert(target, entries);
        }

        let mut edits: HashMap<String, (String, i64)> = HashMap::new();
        for m in messages {
            let Some(e) = parse_edit(m.kind(), m.content(), m.tags()) else {
                continue;
            };
            if deleted.contains(&e.target_id) {
                continue;
            }
            let Some(original) = by_id.get(e.target_id.as_str()) else {
                continue;
            };
            if !original.sender().eq_ignore_ascii_case(m.sender()) {
                continue;
            }
            let replace = match edits.get(&e.target_id) {
                None => true,
                Some((_, cur_ts)) => m.created_at() > *cur_ts,
            };
            if replace {
                edits.insert(e.target_id, (m.content().to_string(), m.created_at()));
            }
        }

        let mut pins: HashMap<String, PinEntry> = HashMap::new();
        for m in messages {
            let Some(p) = parse_pin(m.kind(), m.tags()) else {
                continue;
            };
            let replace = match pins.get(&p.target_id) {
                None => true,
                Some(cur) => {
                    m.created_at() > cur.pinned_at
                        || (m.created_at() == cur.pinned_at && m.cursor() > cur.cursor)
                }
            };
            if replace {
                pins.insert(
                    p.target_id.clone(),
                    PinEntry {
                        target_id: p.target_id,
                        op: p.op,
                        pinned_by: m.sender().to_ascii_lowercase(),
                        pinned_at: m.created_at(),
                        cursor: m.cursor(),
                    },
                );
            }
        }

        Self {
            reactions,
            edits,
            deleted,
            pins,
        }
    }

    pub fn active_pins(&self) -> Vec<&PinEntry> {
        let mut active: Vec<&PinEntry> = self
            .pins
            .values()
            .filter(|p| p.op == PinOp::Add && !self.deleted.contains(&p.target_id))
            .collect();
        active.sort_by(|a, b| a.pinned_at.cmp(&b.pinned_at).then(a.cursor.cmp(&b.cursor)));
        active
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted.contains(id)
    }

    pub fn is_edited(&self, id: &str) -> bool {
        self.edits.contains_key(id)
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.get(id).is_some_and(|p| p.op == PinOp::Add)
    }

    pub fn effective_content<'a>(&'a self, id: &str, original: &'a str) -> &'a str {
        self.edits
            .get(id)
            .map(|(c, _)| c.as_str())
            .unwrap_or(original)
    }
}
