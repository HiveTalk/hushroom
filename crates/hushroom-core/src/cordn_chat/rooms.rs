//! The room list: groups as rooms, coordinators as servers and folders as
//! categories, with each room's members.

use super::*;

impl Cordn {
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
            let other_pk = if direct {
                g.other_member.clone()
            } else {
                None
            };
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
                icon: None,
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
                icon: None,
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
                let is_admin = group
                    .metadata
                    .as_ref()
                    .is_some_and(|m| m.is_admin(&pk));
                ChatMember {
                    bot: false,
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
