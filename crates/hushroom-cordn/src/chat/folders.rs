//! LWW per-field chat folders and per-chat/folder mute & invite-admit state matching `ChatFolders.kt`.

use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub const FOLDER_EVENT_KIND: u16 = 30078;
pub const SCHEMA_VERSION: i64 = 1;
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_GREETING: usize = 500;
pub const MAX_FOLDERS: usize = 64;
pub const TOMBSTONE_TTL_SECONDS: i64 = 90 * 24 * 3600;
pub const MUTE_FOREVER: i64 = i64::MAX;
pub const MUTE_NONE: i64 = 0;
pub const MUTE_3H_SECONDS: i64 = 3 * 3600;
pub const MUTE_24H_SECONDS: i64 = 24 * 3600;

/// What a chat's greeting says when it keeps none of its own words: one
/// naming the group, telling the newcomer they see nothing from before they
/// arrived (the Cordn web client's default, verbatim).
pub fn default_greeting(group_name: &str) -> String {
    let name = group_name.trim();
    let name = if name.is_empty() { "this group" } else { name };
    format!(
        "Welcome to {name}! You cannot see anything posted before you arrived. Go ahead and introduce yourself. 👋"
    )
}

pub fn random_id() -> String {
    let mut b = [0u8; 8];
    rand::rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn random_device_tag() -> String {
    let mut b = [0u8; 4];
    rand::rng().fill_bytes(&mut b);
    hex::encode(b)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stamp {
    pub at: i64,
    pub by: String,
}

impl Stamp {
    pub fn zero() -> Self {
        Self {
            at: 0,
            by: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lww<T> {
    pub value: T,
    pub stamp: Stamp,
}

impl<T: Clone> Lww<T> {
    pub fn pick(&self, other: &Self) -> Self {
        if other.stamp > self.stamp {
            other.clone()
        } else {
            self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: Lww<String>,
    pub position: Lww<i32>,
    pub deleted: Lww<bool>,
    pub mute_until: Lww<i64>,
    pub auto_admit: Lww<bool>,
    pub greet: Lww<bool>,
    pub greet_text: Lww<String>,
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

/// The key of a chat's own auto-admit setting in its entry's extra fields.
const ADMIT_KEY: &str = "admit";
/// The keys of a chat's own greeting settings in its entry's extra fields,
/// beside Cordn's per-folder ones: `"greet": [bool, at, by]` and
/// `"greet_text": [string, at, by]`.
const GREET_KEY: &str = "greet";
const GREET_TEXT_KEY: &str = "greet_text";
/// The key of a chat's pinned state in its entry's extra fields:
/// `"pin": [bool, at, by]`.
pub const PIN_KEY: &str = "pin";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatEntry {
    pub gid: String,
    pub folder_id: Lww<Option<String>>,
    pub mute_until: Lww<i64>,
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderDoc {
    pub folders: Vec<Folder>,
    pub chats: Vec<ChatEntry>,
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

impl FolderDoc {
    pub fn live_folders(&self) -> Vec<&Folder> {
        let mut out: Vec<&Folder> = self.folders.iter().filter(|f| !f.deleted.value).collect();
        out.sort_by(|a, b| {
            a.position
                .value
                .cmp(&b.position.value)
                .then_with(|| {
                    a.name
                        .value
                        .to_lowercase()
                        .cmp(&b.name.value.to_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub fn folder_of(&self, gid: &str) -> Option<&str> {
        let id = self
            .chats
            .iter()
            .find(|c| c.gid == gid)?
            .folder_id
            .value
            .as_deref()?;
        self.folders
            .iter()
            .any(|f| f.id == id && !f.deleted.value)
            .then_some(id)
    }

    pub fn auto_admit_of(&self, id: &str) -> bool {
        if let Some(f) = self.folders.iter().find(|f| f.id == id && !f.deleted.value) {
            return f.auto_admit.value;
        }
        // A chat's own setting, which Hushroom keeps beside Cordn's per-folder
        // one, goes before its folder's.
        if let Some(admit) = self
            .chats
            .iter()
            .find(|c| c.gid == id)
            .and_then(ChatEntry::own_admit)
        {
            return admit;
        }
        // Or if the chat belongs to a folder with auto_admit enabled
        if let Some(fid) = self.folder_of(id) {
            return self.auto_admit_of(fid);
        }
        false
    }

    pub fn greet_of(&self, id: &str) -> bool {
        if let Some(f) = self.folders.iter().find(|f| f.id == id && !f.deleted.value) {
            return f.greet.value;
        }
        // A chat's own setting, which Hushroom keeps beside Cordn's per-folder
        // one, goes before its folder's.
        if let Some(greet) = self
            .chats
            .iter()
            .find(|c| c.gid == id)
            .and_then(ChatEntry::own_greet)
        {
            return greet;
        }
        if let Some(fid) = self.folder_of(id) {
            return self.greet_of(fid);
        }
        false
    }

    pub fn greet_text_of(&self, id: &str) -> &str {
        if let Some(f) = self.folders.iter().find(|f| f.id == id && !f.deleted.value) {
            return f.greet_text.value.as_str();
        }
        if let Some(text) = self
            .chats
            .iter()
            .find(|c| c.gid == id)
            .and_then(ChatEntry::own_greet_text)
        {
            return text;
        }
        if let Some(fid) = self.folder_of(id) {
            return self.greet_text_of(fid);
        }
        ""
    }

    pub fn mute_of(&self, gid: &str, now_seconds: i64) -> i64 {
        let chat_mute = self
            .chats
            .iter()
            .find(|c| c.gid == gid)
            .map(|c| c.mute_until.value)
            .unwrap_or(MUTE_NONE);
        let folder_mute = self
            .folder_of(gid)
            .and_then(|fid| self.folders.iter().find(|f| f.id == fid))
            .map(|f| f.mute_until.value)
            .unwrap_or(MUTE_NONE);
        let best = chat_mute.max(folder_mute);
        if best > now_seconds { best } else { MUTE_NONE }
    }

    /// When the soonest of the mutes that end, and haven't yet, ends.
    pub fn next_mute_end(&self, now_seconds: i64) -> Option<i64> {
        self.chats
            .iter()
            .map(|c| c.mute_until.value)
            .chain(
                self.folders
                    .iter()
                    .filter(|f| !f.deleted.value)
                    .map(|f| f.mute_until.value),
            )
            .filter(|&until| until > now_seconds && until != MUTE_FOREVER)
            .min()
    }

    pub fn next_stamp(&self, now_seconds: i64, by: &str) -> Stamp {
        let hi_folder = self
            .folders
            .iter()
            .map(|f| {
                f.name
                    .stamp
                    .at
                    .max(f.position.stamp.at)
                    .max(f.deleted.stamp.at)
                    .max(f.mute_until.stamp.at)
                    .max(f.auto_admit.stamp.at)
                    .max(f.greet.stamp.at)
                    .max(f.greet_text.stamp.at)
            })
            .max()
            .unwrap_or(0);
        let hi_chat = self
            .chats
            .iter()
            .map(|c| {
                c.folder_id
                    .stamp
                    .at
                    .max(c.mute_until.stamp.at)
                    .max(c.own_admit_stamp().map_or(0, |s| s.at))
                    .max(c.own_greet_stamp().map_or(0, |s| s.at))
                    .max(c.own_greet_text_stamp().map_or(0, |s| s.at))
                    .max(c.pin_stamp().map_or(0, |s| s.at))
            })
            .max()
            .unwrap_or(0);
        Stamp {
            at: now_seconds.max(hi_folder.max(hi_chat) + 1),
            by: by.to_string(),
        }
    }

    pub fn create(&self, name: &str, now_seconds: i64, by: &str) -> Option<(Self, String)> {
        if self.live_folders().len() >= MAX_FOLDERS {
            return None;
        }
        let s = self.next_stamp(now_seconds, by);
        let pos = self
            .live_folders()
            .iter()
            .map(|f| f.position.value)
            .max()
            .unwrap_or(-1)
            + 1;
        let id = random_id();
        let mut next = self.clone();
        next.folders.push(Folder {
            id: id.clone(),
            name: Lww {
                value: clean_name(name),
                stamp: s.clone(),
            },
            position: Lww {
                value: pos,
                stamp: s.clone(),
            },
            deleted: Lww {
                value: false,
                stamp: s,
            },
            mute_until: Lww {
                value: MUTE_NONE,
                stamp: Stamp::zero(),
            },
            auto_admit: Lww {
                value: false,
                stamp: Stamp::zero(),
            },
            greet: Lww {
                value: false,
                stamp: Stamp::zero(),
            },
            greet_text: Lww {
                value: String::new(),
                stamp: Stamp::zero(),
            },
            extra: BTreeMap::new(),
        });
        Some((next, id))
    }

    pub fn move_chat(
        &self,
        gid: &str,
        folder_id: Option<&str>,
        now_seconds: i64,
        by: &str,
    ) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.folder_id = Lww {
                value: folder_id.map(str::to_string),
                stamp: s,
            };
        } else {
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: folder_id.map(str::to_string),
                    stamp: s,
                },
                mute_until: Lww {
                    value: MUTE_NONE,
                    stamp: Stamp::zero(),
                },
                extra: BTreeMap::new(),
            });
        }
        next
    }

    pub fn mute_chat(&self, gid: &str, until: i64, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.mute_until = Lww {
                value: until,
                stamp: s,
            };
        } else {
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: None,
                    stamp: Stamp::zero(),
                },
                mute_until: Lww {
                    value: until,
                    stamp: s,
                },
                extra: BTreeMap::new(),
            });
        }
        next
    }

    pub fn mute_folder(&self, id: &str, until: i64, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        for f in &mut next.folders {
            if f.id == id {
                f.mute_until = Lww {
                    value: until,
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn set_auto_admit(&self, id: &str, admit: bool, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        for f in &mut next.folders {
            if f.id == id {
                f.auto_admit = Lww {
                    value: admit,
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    /// Sets whether a chat is pinned to the top of the conversation list.
    /// It goes in the chat's entry as `"pin": [bool, at, by]` so merging
    /// paired devices keeps the newer choice.
    pub fn set_pin_chat(&self, gid: &str, pinned: bool, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let value = json!([pinned, s.at, s.by]);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.extra.insert(PIN_KEY.to_string(), value);
        } else {
            let mut extra = BTreeMap::new();
            extra.insert(PIN_KEY.to_string(), value);
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: None,
                    stamp: Stamp::zero(),
                },
                mute_until: Lww {
                    value: MUTE_NONE,
                    stamp: Stamp::zero(),
                },
                extra,
            });
        }
        next
    }

    /// Whether a chat is pinned.
    pub fn is_pinned(&self, gid: &str) -> bool {
        self.chats
            .iter()
            .find(|c| c.gid == gid)
            .is_some_and(ChatEntry::is_pinned)
    }

    /// All gids currently pinned, in entry order.
    pub fn pinned_chats(&self) -> Vec<String> {
        self.chats
            .iter()
            .filter(|c| c.is_pinned())
            .map(|c| c.gid.clone())
            .collect()
    }

    /// Sets whether one chat admits join requests by itself, apart from its
    /// folder. It goes in the chat's entry as `"admit": [value, at, by]`, a
    /// stamped value as Cordn's own are, so that merging two devices' copies
    /// keeps the newer choice; Cordn clients that don't know the key keep it
    /// as it is.
    pub fn set_auto_admit_chat(&self, gid: &str, admit: bool, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let value = json!([admit, s.at, s.by]);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.extra.insert(ADMIT_KEY.to_string(), value);
        } else {
            let mut extra = BTreeMap::new();
            extra.insert(ADMIT_KEY.to_string(), value);
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: None,
                    stamp: Stamp::zero(),
                },
                mute_until: Lww {
                    value: MUTE_NONE,
                    stamp: Stamp::zero(),
                },
                extra,
            });
        }
        next
    }

    /// Sets whether one chat greets the members this device adds to it,
    /// apart from its folder, as [`set_auto_admit_chat`] keeps that choice.
    pub fn set_greet_chat(&self, gid: &str, greet: bool, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let value = json!([greet, s.at, s.by]);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.extra.insert(GREET_KEY.to_string(), value);
        } else {
            let mut extra = BTreeMap::new();
            extra.insert(GREET_KEY.to_string(), value);
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: None,
                    stamp: Stamp::zero(),
                },
                mute_until: Lww {
                    value: MUTE_NONE,
                    stamp: Stamp::zero(),
                },
                extra,
            });
        }
        next
    }

    /// Sets one chat's own greeting text, apart from its folder's. An empty
    /// text keeps no custom words: the default naming the group is sent.
    pub fn set_greet_text_chat(&self, gid: &str, text: &str, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let cleaned: String = text.trim().chars().take(MAX_GREETING).collect();
        let value = json!([cleaned, s.at, s.by]);
        let mut next = self.clone();
        if let Some(existing) = next.chats.iter_mut().find(|c| c.gid == gid) {
            existing.extra.insert(GREET_TEXT_KEY.to_string(), value);
        } else {
            let mut extra = BTreeMap::new();
            extra.insert(GREET_TEXT_KEY.to_string(), value);
            next.chats.push(ChatEntry {
                gid: gid.to_string(),
                folder_id: Lww {
                    value: None,
                    stamp: Stamp::zero(),
                },
                mute_until: Lww {
                    value: MUTE_NONE,
                    stamp: Stamp::zero(),
                },
                extra,
            });
        }
        next
    }

    pub fn set_greet(&self, id: &str, greet: bool, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        for f in &mut next.folders {
            if f.id == id {
                f.greet = Lww {
                    value: greet,
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn set_greet_text(&self, id: &str, text: &str, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        let cleaned: String = text.trim().chars().take(MAX_GREETING).collect();
        for f in &mut next.folders {
            if f.id == id {
                f.greet_text = Lww {
                    value: cleaned.clone(),
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn delete_folder(&self, id: &str, now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        for f in &mut next.folders {
            if f.id == id {
                f.deleted = Lww {
                    value: true,
                    stamp: s.clone(),
                };
            }
        }
        for c in &mut next.chats {
            if c.folder_id.value.as_deref() == Some(id) {
                c.folder_id = Lww {
                    value: None,
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn rename(&self, id: &str, name: &str, now_seconds: i64, by: &str) -> Self {
        let clean = clean_name(name);
        if clean.is_empty() {
            return self.clone();
        }
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        for f in &mut next.folders {
            if f.id == id {
                f.name = Lww {
                    value: clean.clone(),
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn reorder(&self, ordered_ids: &[String], now_seconds: i64, by: &str) -> Self {
        let s = self.next_stamp(now_seconds, by);
        let mut next = self.clone();
        let mut rank: BTreeMap<&str, i32> = BTreeMap::new();
        for (i, id) in ordered_ids.iter().enumerate() {
            rank.insert(id.as_str(), i as i32);
        }
        let tail_start = ordered_ids.len() as i32;
        let mut tail = 0i32;
        for f in &mut next.folders {
            if f.deleted.value {
                continue;
            }
            let pos = match rank.get(f.id.as_str()) {
                Some(&p) => p,
                None => {
                    let p = tail_start + tail;
                    tail += 1;
                    p
                }
            };
            if f.position.value != pos {
                f.position = Lww {
                    value: pos,
                    stamp: s.clone(),
                };
            }
        }
        next
    }

    pub fn prune(&self, now_seconds: i64) -> Self {
        let cutoff = now_seconds - TOMBSTONE_TTL_SECONDS;
        let folders: Vec<Folder> = self
            .folders
            .iter()
            .filter(|f| !(f.deleted.value && f.deleted.stamp.at < cutoff))
            .cloned()
            .collect();
        let live_ids: HashSet<&str> = folders
            .iter()
            .filter(|f| !f.deleted.value)
            .map(|f| f.id.as_str())
            .collect();
        let chats: Vec<ChatEntry> = self
            .chats
            .iter()
            .filter(|c| {
                let unfiled = c
                    .folder_id
                    .value
                    .as_deref()
                    .is_none_or(|fid| !live_ids.contains(fid));
                let unmuted = c.mute_until.value <= now_seconds;
                let oldest = c.folder_id.stamp.at.max(c.mute_until.stamp.at);
                !(unfiled && unmuted && oldest < cutoff && c.extra.is_empty())
            })
            .cloned()
            .collect();
        Self {
            folders,
            chats,
            extra: self.extra.clone(),
        }
    }

    pub fn encode(&self) -> String {
        let mut folders = self.folders.clone();
        folders.sort_by(|a, b| a.id.cmp(&b.id));
        let mut chats = self.chats.clone();
        chats.sort_by(|a, b| a.gid.cmp(&b.gid));

        let mut root = serde_json::Map::new();
        root.insert("v".into(), json!(SCHEMA_VERSION));
        root.insert(
            "folders".into(),
            Value::Array(
                folders
                    .iter()
                    .map(|f| {
                        let mut m = serde_json::Map::new();
                        m.insert("id".into(), json!(f.id));
                        m.insert(
                            "name".into(),
                            json!([f.name.value, f.name.stamp.at, f.name.stamp.by]),
                        );
                        m.insert(
                            "pos".into(),
                            json!([f.position.value, f.position.stamp.at, f.position.stamp.by]),
                        );
                        m.insert(
                            "del".into(),
                            json!([f.deleted.value, f.deleted.stamp.at, f.deleted.stamp.by]),
                        );
                        m.insert(
                            "mute".into(),
                            json!([
                                f.mute_until.value,
                                f.mute_until.stamp.at,
                                f.mute_until.stamp.by
                            ]),
                        );
                        if f.auto_admit.value || f.auto_admit.stamp.at > 0 {
                            m.insert(
                                "admit".into(),
                                json!([
                                    f.auto_admit.value,
                                    f.auto_admit.stamp.at,
                                    f.auto_admit.stamp.by
                                ]),
                            );
                        }
                        if f.greet.value || f.greet.stamp.at > 0 {
                            m.insert(
                                "greet".into(),
                                json!([f.greet.value, f.greet.stamp.at, f.greet.stamp.by]),
                            );
                        }
                        if !f.greet_text.value.is_empty() || f.greet_text.stamp.at > 0 {
                            m.insert(
                                "greet_text".into(),
                                json!([
                                    f.greet_text.value,
                                    f.greet_text.stamp.at,
                                    f.greet_text.stamp.by
                                ]),
                            );
                        }
                        for (k, v) in &f.extra {
                            m.insert(k.clone(), v.clone());
                        }
                        Value::Object(m)
                    })
                    .collect(),
            ),
        );
        root.insert(
            "chats".into(),
            Value::Array(
                chats
                    .iter()
                    .map(|c| {
                        let mut m = serde_json::Map::new();
                        m.insert("gid".into(), json!(c.gid));
                        m.insert(
                            "folder".into(),
                            json!([
                                c.folder_id.value,
                                c.folder_id.stamp.at,
                                c.folder_id.stamp.by
                            ]),
                        );
                        m.insert(
                            "mute".into(),
                            json!([
                                c.mute_until.value,
                                c.mute_until.stamp.at,
                                c.mute_until.stamp.by
                            ]),
                        );
                        for (k, v) in &c.extra {
                            m.insert(k.clone(), v.clone());
                        }
                        Value::Object(m)
                    })
                    .collect(),
            ),
        );
        for (k, v) in &self.extra {
            root.insert(k.clone(), v.clone());
        }
        Value::Object(root).to_string()
    }

    pub fn decode(text: &str) -> Self {
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let mut seen_f = HashSet::new();
        let folders = o
            .get("folders")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        let f = v.as_object()?;
                        let id = f.get("id")?.as_str()?.trim();
                        if id.is_empty() || !seen_f.insert(id.to_string()) {
                            return None;
                        }
                        let name = lww_str(f.get("name"))?;
                        let fallback_stamp = name.stamp.clone();
                        let extra: BTreeMap<String, Value> = f
                            .iter()
                            .filter(|(k, _)| {
                                !matches!(
                                    k.as_str(),
                                    "id" | "name"
                                        | "pos"
                                        | "del"
                                        | "mute"
                                        | "admit"
                                        | "greet"
                                        | "greet_text"
                                )
                            })
                            .map(|(k, val)| (k.clone(), val.clone()))
                            .collect();
                        Some(Folder {
                            id: id.to_string(),
                            name,
                            position: lww_i32(f.get("pos")).unwrap_or_else(|| Lww {
                                value: 0,
                                stamp: fallback_stamp.clone(),
                            }),
                            deleted: lww_bool(f.get("del")).unwrap_or_else(|| Lww {
                                value: false,
                                stamp: fallback_stamp.clone(),
                            }),
                            mute_until: lww_i64(f.get("mute")).unwrap_or(Lww {
                                value: MUTE_NONE,
                                stamp: fallback_stamp,
                            }),
                            auto_admit: lww_bool(f.get("admit")).unwrap_or_else(|| Lww {
                                value: false,
                                stamp: Stamp::zero(),
                            }),
                            greet: lww_bool(f.get("greet")).unwrap_or_else(|| Lww {
                                value: false,
                                stamp: Stamp::zero(),
                            }),
                            greet_text: lww_str(f.get("greet_text"))
                                .map(|mut l| {
                                    l.value = l.value.chars().take(MAX_GREETING).collect();
                                    l
                                })
                                .unwrap_or_else(|| Lww {
                                    value: String::new(),
                                    stamp: Stamp::zero(),
                                }),
                            extra,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut seen_c = HashSet::new();
        let chats = o
            .get("chats")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        let c = v.as_object()?;
                        let gid = c.get("gid")?.as_str()?.trim();
                        if gid.is_empty() || !seen_c.insert(gid.to_string()) {
                            return None;
                        }
                        let folder = c.get("folder")?.as_array()?;
                        let stamp = stamp_at(folder, 1)?;
                        let folder_val = match folder.first()? {
                            Value::Null => None,
                            Value::String(s) => Some(s.clone()),
                            _ => return None,
                        };
                        let extra: BTreeMap<String, Value> = c
                            .iter()
                            .filter(|(k, _)| !matches!(k.as_str(), "gid" | "folder" | "mute"))
                            .map(|(k, val)| (k.clone(), val.clone()))
                            .collect();
                        Some(ChatEntry {
                            gid: gid.to_string(),
                            folder_id: Lww {
                                value: folder_val,
                                stamp: stamp.clone(),
                            },
                            mute_until: lww_i64(c.get("mute")).unwrap_or(Lww {
                                value: MUTE_NONE,
                                stamp,
                            }),
                            extra,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let extra: BTreeMap<String, Value> = o
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "v" | "folders" | "chats"))
            .map(|(k, val)| (k.clone(), val.clone()))
            .collect();

        Self {
            folders,
            chats,
            extra,
        }
    }

    pub fn merge(&self, other: &Self) -> Self {
        let mut folders: BTreeMap<String, Folder> = self
            .folders
            .iter()
            .cloned()
            .map(|f| (f.id.clone(), f))
            .collect();
        for f in &other.folders {
            folders
                .entry(f.id.clone())
                .and_modify(|own| {
                    *own = Folder {
                        id: f.id.clone(),
                        name: own.name.pick(&f.name),
                        position: own.position.pick(&f.position),
                        deleted: own.deleted.pick(&f.deleted),
                        mute_until: own.mute_until.pick(&f.mute_until),
                        auto_admit: own.auto_admit.pick(&f.auto_admit),
                        greet: own.greet.pick(&f.greet),
                        greet_text: own.greet_text.pick(&f.greet_text),
                        extra: merge_extra(&own.extra, &f.extra),
                    };
                })
                .or_insert_with(|| f.clone());
        }
        let mut chats: BTreeMap<String, ChatEntry> = self
            .chats
            .iter()
            .cloned()
            .map(|c| (c.gid.clone(), c))
            .collect();
        for c in &other.chats {
            chats
                .entry(c.gid.clone())
                .and_modify(|own| {
                    *own = ChatEntry {
                        gid: c.gid.clone(),
                        folder_id: own.folder_id.pick(&c.folder_id),
                        mute_until: own.mute_until.pick(&c.mute_until),
                        extra: merge_extra(&own.extra, &c.extra),
                    };
                })
                .or_insert_with(|| c.clone());
        }
        Self {
            folders: folders.into_values().collect(),
            chats: chats.into_values().collect(),
            extra: merge_extra(&self.extra, &other.extra),
        }
    }
}

fn merge_extra(
    own: &BTreeMap<String, Value>,
    other: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    let mut out = own.clone();
    for (k, v_other) in other {
        match out.get(k) {
            Some(v_own) => {
                if let (Some(arr_own), Some(arr_other)) = (v_own.as_array(), v_other.as_array())
                    && let (Some(s_own), Some(s_other)) =
                        (stamp_at(arr_own, 1), stamp_at(arr_other, 1))
                {
                    if s_other > s_own {
                        out.insert(k.clone(), v_other.clone());
                    }
                    continue;
                }
                out.insert(k.clone(), v_other.clone());
            }
            None => {
                out.insert(k.clone(), v_other.clone());
            }
        }
    }
    out
}

fn clean_name(name: &str) -> String {
    name.trim().chars().take(MAX_NAME_CHARS).collect()
}

fn stamp_at(arr: &[Value], i: usize) -> Option<Stamp> {
    let at = arr.get(i)?.as_i64()?;
    let by = arr
        .get(i + 1)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(Stamp { at, by })
}

fn lww_str(v: Option<&Value>) -> Option<Lww<String>> {
    let a = v?.as_array()?;
    Some(Lww {
        value: a.first()?.as_str()?.to_string(),
        stamp: stamp_at(a, 1)?,
    })
}

fn lww_i32(v: Option<&Value>) -> Option<Lww<i32>> {
    let a = v?.as_array()?;
    Some(Lww {
        value: a.first()?.as_i64()? as i32,
        stamp: stamp_at(a, 1)?,
    })
}

fn lww_i64(v: Option<&Value>) -> Option<Lww<i64>> {
    let a = v?.as_array()?;
    Some(Lww {
        value: a.first()?.as_i64()?,
        stamp: stamp_at(a, 1)?,
    })
}

fn lww_bool(v: Option<&Value>) -> Option<Lww<bool>> {
    let a = v?.as_array()?;
    Some(Lww {
        value: a.first()?.as_bool()?,
        stamp: stamp_at(a, 1)?,
    })
}

impl ChatEntry {
    /// The chat's own auto-admit setting, if it has one: a stamped
    /// `[value, at, by]`, or a bare value as the first builds wrote it.
    fn own_admit(&self) -> Option<bool> {
        match self.extra.get(ADMIT_KEY)? {
            Value::Bool(b) => Some(*b),
            Value::Array(arr) => arr.first()?.as_bool(),
            _ => None,
        }
    }

    fn own_admit_stamp(&self) -> Option<Stamp> {
        stamp_at(self.extra.get(ADMIT_KEY)?.as_array()?, 1)
    }

    /// The chat's own greeting switch, as [`own_admit`] reads that one.
    fn own_greet(&self) -> Option<bool> {
        match self.extra.get(GREET_KEY)? {
            Value::Bool(b) => Some(*b),
            Value::Array(arr) => arr.first()?.as_bool(),
            _ => None,
        }
    }

    /// The chat's own greeting text: a stamped `[text, at, by]`, or a bare
    /// string as an earlier build may have written it.
    fn own_greet_text(&self) -> Option<&str> {
        match self.extra.get(GREET_TEXT_KEY)? {
            Value::String(s) => Some(s.as_str()),
            Value::Array(arr) => arr.first()?.as_str(),
            _ => None,
        }
    }

    fn own_greet_stamp(&self) -> Option<Stamp> {
        stamp_at(self.extra.get(GREET_KEY)?.as_array()?, 1)
    }

    fn own_greet_text_stamp(&self) -> Option<Stamp> {
        stamp_at(self.extra.get(GREET_TEXT_KEY)?.as_array()?, 1)
    }

    /// Whether this chat is pinned to the top.
    pub fn is_pinned(&self) -> bool {
        match self.extra.get(PIN_KEY) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Array(arr)) => arr.first().and_then(Value::as_bool).unwrap_or(false),
            _ => false,
        }
    }

    /// When the pin state was set.
    pub fn pin_stamp(&self) -> Option<Stamp> {
        stamp_at(self.extra.get(PIN_KEY)?.as_array()?, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chats_own_auto_admit_goes_before_its_folders_and_survives_encoding() {
        let (doc, fid) = FolderDoc::default().create("Work", 100, "d1").unwrap();
        let doc = doc
            .move_chat("g1", Some(&fid), 101, "d1")
            .set_auto_admit(&fid, true, 102, "d1");
        assert!(doc.auto_admit_of("g1"), "from its folder");
        let doc = doc.set_auto_admit_chat("g1", false, 103, "d1");
        assert!(!doc.auto_admit_of("g1"), "its own setting goes first");
        let doc = FolderDoc::decode(&doc.encode());
        assert!(!doc.auto_admit_of("g1"));
        assert!(doc.auto_admit_of(&fid));
        assert!(
            FolderDoc::default()
                .set_auto_admit_chat("g2", true, 1, "d")
                .auto_admit_of("g2")
        );
    }

    #[test]
    fn the_next_mute_end_is_the_soonest_that_ends() {
        let doc = FolderDoc::default()
            .mute_chat("forever", MUTE_FOREVER, 100, "d")
            .mute_chat("ended", 150, 100, "d")
            .mute_chat("later", 900, 100, "d")
            .mute_chat("soon", 400, 100, "d");
        assert_eq!(doc.next_mute_end(200), Some(400));
        assert_eq!(doc.next_mute_end(400), Some(900));
        assert_eq!(doc.next_mute_end(900), None);
    }

    #[test]
    fn the_newer_auto_admit_choice_wins_on_both_devices() {
        let base = FolderDoc::default().set_auto_admit_chat("g1", true, 100, "phone");
        let phone = base.clone();
        // The laptop turns it off afterwards.
        let laptop = base.set_auto_admit_chat("g1", false, 200, "laptop");
        assert!(!FolderDoc::merge(&phone, &laptop).auto_admit_of("g1"));
        assert!(!FolderDoc::merge(&laptop, &phone).auto_admit_of("g1"));
    }

    #[test]
    fn a_bare_auto_admit_value_from_earlier_builds_still_reads() {
        let mut doc = FolderDoc::default().set_auto_admit_chat("g1", false, 1, "d");
        doc.chats[0].extra.insert("admit".into(), Value::Bool(true));
        assert!(doc.auto_admit_of("g1"));
    }

    #[test]
    fn live_folders_sorts_by_position_name_id_and_preserves_admit_greet_and_extra() {
        let doc = FolderDoc::default();
        let (doc, id1) = doc.create("Work", 100, "d1").unwrap();
        let (doc, id2) = doc.create("Alpha", 101, "d1").unwrap();
        let doc = doc.rename(&id1, "Projects", 102, "d1");
        let doc = doc.reorder(&[id2.clone(), id1.clone()], 103, "d1");
        let doc = doc
            .set_auto_admit(&id1, true, 104, "d1")
            .set_greet(&id1, true, 105, "d1")
            .set_greet_text(&id1, "Welcome aboard!", 106, "d1");

        let names: Vec<_> = doc
            .live_folders()
            .into_iter()
            .map(|f| f.name.value.as_str())
            .collect();
        assert_eq!(names, vec!["Alpha", "Projects"]);
        assert!(doc.auto_admit_of(&id1));
        assert!(doc.greet_of(&id1));
        assert_eq!(doc.greet_text_of(&id1), "Welcome aboard!");

        // Unknown LWW field roundtrip & LWW merge preservation
        let mut raw: Value = serde_json::from_str(&doc.encode()).unwrap();
        raw["future_root"] = json!({"flag": true});
        raw["folders"][0]["future_flag"] = json!(["yes", 200, "d2"]);
        let decoded = FolderDoc::decode(&raw.to_string());
        let decoded_reencoded = decoded.encode();
        let decoded2 = FolderDoc::decode(&decoded_reencoded);
        assert!(decoded2.extra.contains_key("future_root"));
        assert!(decoded2.folders[0].extra.contains_key("future_flag"));

        let doc = decoded.delete_folder(&id2, 104, "d1");
        assert_eq!(doc.live_folders().len(), 1);
        assert_eq!(doc.live_folders()[0].name.value, "Projects");

        let pruned = doc.prune(104 + TOMBSTONE_TTL_SECONDS + 10);
        assert_eq!(pruned.folders.len(), 1);
        assert_eq!(pruned.folders[0].id, id1);
    }

    #[test]
    fn a_chats_own_greet_goes_before_its_folders_and_survives_encoding() {
        let (doc, fid) = FolderDoc::default().create("Work", 100, "d1").unwrap();
        let doc = doc
            .move_chat("g1", Some(&fid), 101, "d1")
            .set_greet(&fid, true, 102, "d1")
            .set_greet_text(&fid, "Welcome aboard!", 103, "d1");
        assert!(doc.greet_of("g1"), "from its folder");
        assert_eq!(doc.greet_text_of("g1"), "Welcome aboard!");
        let doc = doc
            .set_greet_chat("g1", false, 104, "d1")
            .set_greet_text_chat("g1", "Hi there!", 105, "d1");
        assert!(!doc.greet_of("g1"), "its own setting goes first");
        assert_eq!(doc.greet_text_of("g1"), "Hi there!");
        let doc = FolderDoc::decode(&doc.encode());
        assert!(!doc.greet_of("g1"));
        assert_eq!(doc.greet_text_of("g1"), "Hi there!");
        assert!(doc.greet_of(&fid));
        assert!(
            FolderDoc::default()
                .set_greet_chat("g2", true, 1, "d")
                .greet_of("g2")
        );
    }

    #[test]
    fn the_newer_greet_choice_wins_on_both_devices() {
        let base = FolderDoc::default().set_greet_chat("g1", true, 100, "phone");
        let phone = base.clone();
        let laptop = base.set_greet_chat("g1", false, 200, "laptop");
        assert!(!FolderDoc::merge(&phone, &laptop).greet_of("g1"));
        assert!(!FolderDoc::merge(&laptop, &phone).greet_of("g1"));
    }

    #[test]
    fn pinned_chats_survive_encode_and_lww_merge() {
        let base = FolderDoc::default().set_pin_chat("g1", true, 100, "laptop");
        assert!(base.is_pinned("g1"));
        assert_eq!(base.pinned_chats(), vec!["g1".to_string()]);

        let encoded = base.encode();
        let decoded = FolderDoc::decode(&encoded);
        assert!(decoded.is_pinned("g1"));

        // Phone unpins it later
        let phone = decoded.set_pin_chat("g1", false, 200, "phone");
        assert!(!phone.is_pinned("g1"));

        // Merging phone (newer) and base (older) keeps unpinned on both
        let merged1 = FolderDoc::merge(&base, &phone);
        assert!(!merged1.is_pinned("g1"));
        let merged2 = FolderDoc::merge(&phone, &base);
        assert!(!merged2.is_pinned("g1"));

        // Laptop pins another chat g2 even later
        let laptop = merged1.set_pin_chat("g2", true, 300, "laptop");
        assert!(laptop.is_pinned("g2"));
        assert!(!laptop.is_pinned("g1"));
        assert_eq!(laptop.pinned_chats(), vec!["g2".to_string()]);
    }

    #[test]
    fn the_default_greeting_names_the_group_or_says_this_group() {
        assert_eq!(
            default_greeting("Karrot x Beave chat"),
            "Welcome to Karrot x Beave chat! You cannot see anything posted before you arrived. Go ahead and introduce yourself. 👋"
        );
        assert!(default_greeting("  ").starts_with("Welcome to this group!"));
    }
}
