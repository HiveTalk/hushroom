//! The room list: groups as rooms, coordinators as servers and folders as
//! categories, with each room's members.

use super::*;

/// The kinds a list of chats shows as a group's newest message: what people
/// say, not the joins and settings changes the timeline also shows.
const SHOWN_KINDS: [i32; 7] = [
    hushroom_cordn::chat::kinds::KIND_TEXT,
    hushroom_cordn::chat::kinds::KIND_THREAD_REPLY,
    KIND_POLL,
    KIND_CHESS,
    KIND_CALL,
    hushroom_cordn::chat::kinds::KIND_CALENDAR_DATE,
    hushroom_cordn::chat::kinds::KIND_CALENDAR_TIME,
];

/// A group's newest shown message as a list of chats reads it.
#[derive(Clone, Debug)]
pub(crate) struct LastShown {
    /// When it was sent, in Unix seconds.
    at: u64,
    text: Option<Arc<str>>,
}

/// The coordinator's picture as a server icon: the one its answers
/// announce (CEP-35), else its Nostr profile's, when either is a web URL.
fn coordinator_picture(
    profiles: &HashMap<String, ProfileRecord>,
    server_infos: &HashMap<String, CoordinatorServerInfo>,
    pubkey: &str,
) -> Option<String> {
    let web = |url: Option<&str>| {
        url.map(str::trim)
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .map(str::to_owned)
    };
    server_infos
        .get(&pubkey.to_ascii_lowercase())
        .and_then(|info| web(info.picture.as_deref()))
        .or_else(|| {
            web(profiles
                .get(&pubkey.to_ascii_lowercase())
                .and_then(|profile| profile.details.picture.as_deref()))
        })
}

/// How long the line under a chat's name may be; the row cuts it shorter.
const LINE_CHARS: usize = 120;

/// How many of a group's newest messages are read for its newest shown one:
/// deletions and edits of it come after it, so are among them.
const LAST_WINDOW: usize = 64;

/// The newest of `recent` a list of chats shows that nobody deleted, with
/// its text as its last edit has it.
fn newest_shown(recent: &[MessageRecord]) -> Option<(&MessageRecord, String)> {
    let annotations = hushroom_cordn::chat::AnnotationIndex::build(recent);
    recent
        .iter()
        .rev()
        .find(|m| SHOWN_KINDS.contains(&m.kind) && !annotations.is_deleted(&m.event_id))
        .map(|m| {
            let content = annotations.effective_content(&m.event_id, &m.content);
            (m, content.to_owned())
        })
}

/// One line saying what `m` is, its text being `content` (its last edit's),
/// for under its group's name.
fn shown_line(
    m: &MessageRecord,
    content: &str,
    profiles: &HashMap<String, ProfileRecord>,
) -> Option<Arc<str>> {
    let text = match m.kind {
        KIND_CHESS => parse_chess_nip64(content, &m.tags)
            .alt
            .unwrap_or_else(|| "Chess".to_owned()),
        KIND_CALL => "Call".to_owned(),
        KIND_POLL => format!(
            "Poll: {}",
            notification_text(&snippets::readable(content, profiles))
        ),
        kind if hushroom_cordn::chat::calendar::is_event_kind(kind) => {
            hushroom_cordn::chat::calendar::parse_event(kind, content, &m.tags)
                .map_or_else(|| "Calendar event".to_owned(), |event| event.title)
        }
        _ => notification_text(&snippets::readable(content, profiles)),
    };
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    let line = match line {
        Some(line) => line.to_owned(),
        // Nothing to read: a picture or a file on its own.
        None if m
            .tags
            .iter()
            .any(|t| t.first().map(String::as_str) == Some("imeta")) =>
        {
            "Attachment".to_owned()
        }
        None => return None,
    };
    let line = match line.char_indices().nth(LINE_CHARS) {
        Some((cut, _)) => format!("{}…", line[..cut].trim_end()),
        None => line,
    };
    Some(Arc::from(line))
}

impl Cordn {
    /// `g`'s newest shown message, read again only when the group moved on
    /// since it was last read.
    fn last_shown(
        &self,
        g: &hushroom_cordn::store::GroupInfo,
        profiles: &HashMap<String, ProfileRecord>,
    ) -> Option<LastShown> {
        let mut cache = self.last_shown.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cursor, shown)) = cache.get(&g.gid)
            && *cursor == g.last_cursor
        {
            return shown.clone();
        }
        let shown = self.read_last_shown(&g.gid, profiles);
        cache.insert(g.gid.clone(), (g.last_cursor, shown.clone()));
        shown
    }

    /// Reads `gid`'s newest shown message that nobody deleted, as its last
    /// edit has it.
    fn read_last_shown(
        &self,
        gid: &str,
        profiles: &HashMap<String, ProfileRecord>,
    ) -> Option<LastShown> {
        let recent = self
            .runtime
            .store_latest_messages(gid, LAST_WINDOW)
            .unwrap_or_default();
        let shown = |m: &MessageRecord, content: &str| LastShown {
            at: u64::try_from(m.created_at).unwrap_or(0),
            text: shown_line(m, content, profiles),
        };
        if let Some((m, content)) = newest_shown(&recent) {
            return Some(shown(m, &content));
        }
        // Nothing shown among the newest: the newest before them, unless
        // one of them deleted it.
        let m = self
            .runtime
            .store_latest_of_kinds(gid, &SHOWN_KINDS)
            .ok()
            .flatten()?;
        let deleted = recent.iter().any(|d| {
            d.sender.eq_ignore_ascii_case(&m.sender)
                && hushroom_cordn::chat::references::parse_delete(d.kind, &d.tags)
                    .is_some_and(|del| del.target_id == m.event_id)
        });
        (!deleted).then(|| shown(&m, &m.content))
    }

    pub(super) fn room_index(&self) -> RoomIndex {
        let groups = self.runtime.store_group_infos().unwrap_or_default();
        let call_msgs = self
            .runtime
            .store_messages_of_kind(KIND_CALL)
            .unwrap_or_default();
        let profiles = self.profile_map();
        let folders = self.runtime.store_folders().unwrap_or_default();
        let now_secs = (crate::clock::now_ms() / 1000) as i64;
        let live_folders: HashMap<&str, ServerFolder> = folders
            .live_folders()
            .into_iter()
            .map(|folder| {
                let sf = ServerFolder {
                    id: format!("{FOLDER_PREFIX}{}", folder.id),
                    name: Some(folder.name.value.clone()).filter(|n| !n.is_empty()),
                    color: None,
                };
                (folder.id.as_str(), sf)
            })
            .collect();

        let mut folder_by_group: HashMap<String, ServerFolder> = HashMap::new();
        // Each muted group, with when its mute ends.
        let mut muted_groups: HashMap<String, i64> = HashMap::new();
        for entry in &folders.chats {
            if let Some(fid) = entry.folder_id.value.as_deref()
                && let Some(sf) = live_folders.get(fid)
            {
                folder_by_group.insert(entry.gid.clone(), sf.clone());
            }
            let mute = folders.mute_of(&entry.gid, now_secs);
            if mute > MUTE_NONE {
                muted_groups.insert(entry.gid.clone(), mute);
            }
        }

        let mut rooms = Vec::new();
        let mut coord_channels: HashMap<String, Vec<(String, String, String)>> = HashMap::new();

        for g in groups {
            let rid = room_id(&g.gid);
            let meta_name = g.metadata.as_ref().and_then(|m| own_group_name(&m.name));
            // A group of two is a DM with the other person. As on cordn.net,
            // it is named after them until someone gives it a name of its
            // own; an empty name or cordn.net's `:direct_chat:` marker is none.
            let direct = g.member_count == 2 && g.other_member.is_some();
            let other_pk = if direct { g.other_member.clone() } else { None };
            let peer_profile = other_pk.as_deref().and_then(|pk| profiles.get(pk));
            let name = match meta_name {
                Some(own) => own,
                None if direct => other_pk
                    .as_deref()
                    .map(|pk| display_author(pk, &profiles))
                    .unwrap_or_else(|| "Direct Message".to_owned()),
                None => "Unnamed Group".to_owned(),
            };
            let avatar = peer_profile
                .and_then(|p| p.details.picture.clone())
                .filter(|s| !s.is_empty());
            let (category, category_id) = if direct {
                (String::new(), None)
            } else if let Some(sf) = folder_by_group.get(&g.gid) {
                (
                    sf.name.clone().unwrap_or_default(),
                    Some(Arc::from(sf.id.as_str())),
                )
            } else {
                (String::new(), None)
            };

            let is_voice_channel = !direct
                && g.metadata
                    .as_ref()
                    .and_then(|m| m.icon.as_deref())
                    .is_some_and(super::is_voice_icon);
            let mut voice_started: Option<u64> = None;
            if let Some(calls) = call_msgs.get(&g.gid) {
                for call in calls.iter().rev() {
                    if let Some(ann) = CallAnnouncement::decode(KIND_CALL, &call.tags) {
                        if ann.status == CallStatus::Live {
                            voice_started = Some(call.created_at.max(0) as u64);
                        }
                        break;
                    }
                }
            }

            let shown = if self.last_messages {
                self.last_shown(&g, &profiles)
            } else {
                None
            };
            // A group's own time is in seconds, or milliseconds as some
            // clients wrote it.
            let made = u64::try_from(if g.created_at > 100_000_000_000 {
                g.created_at / 1000
            } else {
                g.created_at
            })
            .unwrap_or(0);
            let last_active = shown.as_ref().map_or(made, |s| s.at.max(made));
            let last_message = shown.and_then(|s| s.text);

            let mute = muted_groups.get(&g.gid).copied();
            let muted = mute.is_some();
            let muted_until = mute
                .filter(|&until| until != MUTE_FOREVER)
                .and_then(|until| u64::try_from(until).ok());
            rooms.push(ChatRoom {
                id: rid.clone(),
                network: Network::Cordn,
                capabilities: Network::Cordn.capabilities(),
                name: name.clone(),
                direct,
                voice: is_voice_channel,
                encrypted: true,
                members: g.member_count as u64,
                unread: u64::from(g.unread_count),
                mentions: u64::from(g.mention_count),
                muted,
                muted_until,
                last_read: None,
                locked: false,
                join_locked: false,
                read_only: false,
                reacts: Reacts::Any,
                slowed: false,
                timed_out_until: None,
                category: category.clone(),
                category_id,
                request: false,
                person: other_pk,
                people: vec![],
                ringing: vec![],
                incoming: false,
                avatar,
                decoration: None,
                nameplate: None,
                style: None,
                upload_limit: DEFAULT_UPLOAD_LIMIT,
                presence: None,
                activity: None,
                activities: Default::default(),
                parent: None,
                forum: false,
                mark: Default::default(),
                unlisted: false,
                tag: None,
                official: false,
                empty: false,
                preview: None,
                voice_started,
                last_active,
                last_message,
            });

            if !direct {
                let coord_pk = g.coordinator_pubkey.trim().to_ascii_lowercase();
                if !coord_pk.is_empty() {
                    coord_channels
                        .entry(coord_pk)
                        .or_default()
                        .push((category, name, rid));
                }
            }
        }

        let mut servers = Vec::new();
        let mut seen_coords = HashSet::new();
        for c in self.runtime.store_coordinators().unwrap_or_default() {
            let coord_pk = c.pubkey.trim().to_ascii_lowercase();
            seen_coords.insert(coord_pk.clone());
            let mut chans = coord_channels.remove(&coord_pk).unwrap_or_default();
            chans.sort_by(|a, b| {
                a.0.is_empty()
                    .cmp(&b.0.is_empty())
                    .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                    .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let npub = encode_npub(&coord_pk).unwrap_or_else(|| coord_pk.clone());
            let name = if !c.label.trim().is_empty() {
                c.label.trim().to_owned()
            } else {
                short_npub(&npub)
            };
            servers.push(ChatServer {
                id: server_id(&coord_pk),
                name,
                channels: chans.into_iter().map(|(_, _, id)| id).collect(),
                discord: false,
                muted: false,
                unavailable: false,
                icon: coordinator_picture(&profiles, &self.coordinator_info, &coord_pk),
                tag: None,
                folder: None,
                hide_muted: false,
                community: false,
                pinned: vec![],
                banner: None,
                verified: false,
                boosts: None,
                events: vec![],
            });
        }

        let mut leftover: Vec<_> = coord_channels.into_iter().collect();
        leftover.sort_by(|a, b| a.0.cmp(&b.0));
        for (coord_pk, mut chans) in leftover {
            if seen_coords.contains(&coord_pk) {
                continue;
            }
            chans.sort_by(|a, b| {
                a.0.is_empty()
                    .cmp(&b.0.is_empty())
                    .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                    .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let npub = encode_npub(&coord_pk).unwrap_or_else(|| coord_pk.clone());
            servers.push(ChatServer {
                id: server_id(&coord_pk),
                name: short_npub(&npub),
                channels: chans.into_iter().map(|(_, _, id)| id).collect(),
                discord: false,
                muted: false,
                unavailable: false,
                icon: coordinator_picture(&profiles, &self.coordinator_info, &coord_pk),
                tag: None,
                folder: None,
                hide_muted: false,
                community: false,
                pinned: vec![],
                banner: None,
                verified: false,
                boosts: None,
                events: vec![],
            });
        }

        rooms.sort_by(|a, b| {
            b.direct
                .cmp(&a.direct)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        RoomIndex { rooms, servers }
    }

    pub(super) fn publish_lists(&self, events: &UnboundedSender<Event>) {
        let _ = events.send(Event::Rooms(self.room_index()));
    }

    pub(super) fn publish_room(&mut self, room: &str, events: &UnboundedSender<Event>) {
        self.publish_members(room, events);
        self.publish_timeline(room, events);
    }

    pub(super) fn publish_members(&self, room: &str, events: &UnboundedSender<Event>) {
        let Some(gid) = parse_room(room) else {
            return;
        };
        let Ok(Some(group)) = self.runtime.store_group(gid) else {
            return;
        };
        let profiles = self.profile_map();
        let member_pks = group_member_pubkeys(&group);
        let mut members: Vec<ChatMember> = member_pks
            .into_iter()
            .map(|pk| {
                let npub = encode_npub(&pk).unwrap_or_else(|| pk.clone());
                let name = display_author(&pk, &profiles);
                let prof = profiles.get(&pk);
                let avatar = prof
                    .and_then(|p| p.details.picture.clone())
                    .filter(|s| !s.is_empty());
                let username = match prof {
                    Some(p) => {
                        let handle = p.details.name.as_deref().filter(|s| !s.is_empty());
                        let nip05 = p.details.nip05.as_deref().filter(|s| !s.is_empty());
                        match (handle, nip05) {
                            (Some(h), Some(n)) => Some(format!("{h} · {n} · {npub}")),
                            (Some(h), None) => Some(format!("{h} · {npub}")),
                            (None, Some(n)) => Some(format!("{n} · {npub}")),
                            (None, None) => Some(npub),
                        }
                    }
                    None => Some(npub),
                };
                let is_admin = group.metadata.as_ref().is_some_and(|m| m.is_admin(&pk));
                let is_bot = prof.as_ref().is_some_and(|p| {
                    p.details.bot
                        || p.details.name.as_deref().is_some_and(|n| {
                            let lower = n.to_lowercase();
                            lower.ends_with("(bot)") || lower.ends_with("[bot]") || lower == "bot"
                        })
                });
                ChatMember {
                    bot: is_bot,
                    id: pk,
                    name,
                    username,
                    role: if is_admin { Role::Admin } else { Role::Member },
                    avatar,
                    decoration: None,
                    nameplate: None,
                    style: None,
                    group: None,
                    group_icon: None,
                    role_icon: None,
                    presence: None,
                    color: None,
                    activity: None,
                    activities: Default::default(),
                    roles: Arc::default(),
                    timed_out_until: None,
                    tag: None,
                    boosting_since: None,
                }
            })
            .collect();
        sort_members(&mut members);
        let _ = events.send(Event::Members {
            room: room.to_owned(),
            members: Ok(members),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    fn message(id: &str, kind: i32, content: &str, tags: Vec<Vec<String>>) -> MessageRecord {
        MessageRecord {
            gid: "g".into(),
            cursor: 0,
            event_id: id.into(),
            sender: ALICE.into(),
            kind,
            created_at: 1,
            at_ms: 1000,
            direction: "in".into(),
            content: content.into(),
            tags,
            media_key: None,
        }
    }

    fn about(id: &str, kind: i32) -> Vec<Vec<String>> {
        vec![
            vec!["e".into(), id.into()],
            vec!["k".into(), kind.to_string()],
        ]
    }

    #[test]
    fn coordinator_picture_comes_from_its_cached_profile() {
        let pk = "a".repeat(64);
        let profile = ProfileRecord {
            pubkey: pk.clone(),
            details: ProfileDetails {
                picture: Some(" https://cordn.example/icon.png ".into()),
                ..Default::default()
            },
            updated_at: 0,
        };
        let profiles = HashMap::from([(pk.clone(), profile)]);

        assert_eq!(
            coordinator_picture(&profiles, &HashMap::new(), &pk.to_ascii_uppercase()),
            Some("https://cordn.example/icon.png".into())
        );
    }

    #[test]
    fn coordinator_picture_prefers_what_the_coordinator_announced() {
        let pk = "c".repeat(64);
        let profile = ProfileRecord {
            pubkey: pk.clone(),
            details: ProfileDetails {
                picture: Some("https://cordn.example/profile.png".into()),
                ..Default::default()
            },
            updated_at: 0,
        };
        let info = CoordinatorServerInfo {
            picture: Some("https://cordn.example/announced.png".into()),
            ..Default::default()
        };

        assert_eq!(
            coordinator_picture(
                &HashMap::from([(pk.clone(), profile)]),
                &HashMap::from([(pk.clone(), info)]),
                &pk,
            ),
            Some("https://cordn.example/announced.png".into())
        );
    }

    #[test]
    fn coordinator_picture_ignores_non_web_urls() {
        let pk = "b".repeat(64);
        let profile = ProfileRecord {
            pubkey: pk.clone(),
            details: ProfileDetails {
                picture: Some("file:///etc/passwd".into()),
                ..Default::default()
            },
            updated_at: 0,
        };
        let info = CoordinatorServerInfo {
            picture: Some("javascript:alert(1)".into()),
            ..Default::default()
        };

        assert_eq!(
            coordinator_picture(
                &HashMap::from([(pk.clone(), profile)]),
                &HashMap::from([(pk.clone(), info)]),
                &pk,
            ),
            None
        );
    }

    #[test]
    fn a_deleted_message_is_not_the_newest_shown() {
        let text = hushroom_cordn::chat::kinds::KIND_TEXT;
        let recent = [
            message("a", text, "kept", vec![]),
            message("b", text, "taken back", vec![]),
            message(
                "d",
                hushroom_cordn::chat::kinds::KIND_DELETION,
                "",
                about("b", text),
            ),
        ];
        let (m, content) = newest_shown(&recent).unwrap();
        assert_eq!((m.event_id.as_str(), content.as_str()), ("a", "kept"));
    }

    #[test]
    fn an_edited_message_shows_as_edited() {
        let text = hushroom_cordn::chat::kinds::KIND_TEXT;
        let recent = [
            message("a", text, "frist", vec![]),
            message(
                "e",
                hushroom_cordn::chat::kinds::KIND_EDIT,
                "first",
                about("a", text),
            ),
        ];
        let (m, content) = newest_shown(&recent).unwrap();
        assert_eq!((m.event_id.as_str(), content.as_str()), ("a", "first"));
    }
}
