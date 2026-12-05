//! The account's snapshot: what the application model needs to know about the
//! account besides its rooms, rebuilt from the store whenever it changes.

use super::*;

impl Cordn {
    pub(super) fn snapshot(&self) -> CordnSnapshot {
        let profiles = self.profile_map();
        let pk = self.runtime.pubkey_hex();
        let own_profile = profiles.get(&pk);
        let groups = self.runtime.store_snapshot_groups().unwrap_or_default();
        let group_names: HashMap<String, String> = groups
            .iter()
            .map(|g| {
                let name = g
                    .metadata
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_default();
                (g.gid.clone(), name)
            })
            .collect();
        let admin_rooms: HashSet<String> = groups
            .iter()
            .filter(|g| g.metadata.as_ref().is_none_or(|m| m.is_admin(&pk)))
            .map(|g| room_id(&g.gid))
            .collect();
        let room_descriptions: HashMap<String, String> = groups
            .iter()
            .map(|g| {
                let desc = g
                    .metadata
                    .as_ref()
                    .and_then(|m| m.description.clone())
                    .unwrap_or_default();
                (room_id(&g.gid), desc)
            })
            .collect();

        let mut contacts: Vec<Contact> = profiles
            .values()
            .filter(|p| !p.pubkey.eq_ignore_ascii_case(&pk))
            .map(|p| {
                let npub = encode_npub(&p.pubkey).unwrap_or_else(|| p.pubkey.clone());
                let name = display_author(&p.pubkey, &profiles);
                Contact {
                    name,
                    detail: npub,
                    id: p.pubkey.clone(),
                    avatar: p.details.picture.clone().filter(|s| !s.is_empty()),
                    discord: false,
                }
            })
            .collect();
        contacts.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.detail.cmp(&b.detail))
        });

        let coordinators = self
            .runtime
            .store_coordinators()
            .unwrap_or_default()
            .into_iter()
            .map(|c| coordinator_summary(&c))
            .collect();

        let welcomes = self
            .runtime
            .store_pending_welcomes()
            .unwrap_or_default()
            .into_iter()
            .map(|w| welcome_summary(&w, &profiles))
            .collect();

        let join_requests = self
            .runtime
            .store_pending_join_requests()
            .unwrap_or_default()
            .into_iter()
            .map(|r| join_request_summary(&r, &group_names, &profiles))
            .collect();

        let mut active_calls: HashMap<String, CallAnnouncement> = HashMap::new();
        for g in &groups {
            if let Ok(msgs) = self.runtime.store_messages(&g.gid) {
                for m in msgs.iter().rev() {
                    if m.kind == KIND_CALL
                        && let Some(ann) = CallAnnouncement::decode(m.kind, &m.tags)
                    {
                        if ann.status == CallStatus::Live {
                            active_calls.insert(room_id(&g.gid), ann);
                        }
                        break;
                    }
                }
            }
        }

        let md_cfg = self.runtime.md_config().unwrap_or_default();

        CordnSnapshot {
            pubkey_hex: pk,
            npub: self.runtime.npub(),
            is_remote_signer: self.runtime.is_remote_signer(),
            nip46_relays: self.runtime.nip46_relays(),
            default_group_link: instance::active().welcome_group_link.to_string(),
            coordinators,
            discovery_relays: self.runtime.store_discovery_relays().unwrap_or_default(),
            relay_health: relay_health(self.runtime.relay_statuses()),
            search_relays: self.runtime.store_search_relays().unwrap_or_default(),
            blossom_servers: self.runtime.store_blossom_servers().unwrap_or_default(),
            call_servers: self.runtime.store_call_servers().unwrap_or_default(),
            call_service_active: self
                .runtime
                .store_call_service_active()
                .unwrap_or_else(|_| instance::active().call_service.to_owned()),
            admin_rooms,
            room_descriptions,
            contacts,
            welcomes,
            join_requests,
            answered_join_requests: self
                .runtime
                .answered_join_requests_count()
                .unwrap_or(0),
            group_links: self.group_links.clone(),
            folders: self.runtime.store_folders().unwrap_or_default(),
            multi_device_enabled: md_cfg.enabled,
            multi_device_last_synced: md_cfg.last_synced_at,
            own_name: own_profile
                .and_then(|p| p.details.name.clone())
                .unwrap_or_default(),
            own_display_name: own_profile
                .and_then(|p| p.details.display_name.clone())
                .unwrap_or_default(),
            own_about: own_profile
                .and_then(|p| p.details.about.clone())
                .unwrap_or_default(),
            own_picture: own_profile.and_then(|p| p.details.picture.clone()),
            own_nip05: own_profile.and_then(|p| p.details.nip05.clone()),
            emoji_packs: self.emoji_packs.clone(),
            user_gifs: self.user_gifs.clone(),
            custom_emoji_pictures: self.custom_emoji_pictures.clone(),
            active_calls,
        }
    }

    pub(super) fn publish_snapshot(&self, events: &UnboundedSender<Event>) {
        let _ = events.send(Event::Cordn(self.snapshot()));
    }
}

/// The pool's word on each relay, as the snapshot says it.
fn relay_health(
    statuses: HashMap<String, hushroom_cordn::nostr::relay::RelayStatus>,
) -> HashMap<String, RelayHealth> {
    use hushroom_cordn::nostr::relay::PeerHealthState;
    statuses
        .into_iter()
        .filter_map(|(url, status)| {
            let state = match status.state {
                PeerHealthState::Connecting => RelayState::Connecting,
                PeerHealthState::Connected => RelayState::Connected,
                PeerHealthState::Backoff => RelayState::Reconnecting,
                PeerHealthState::Unreachable => RelayState::Unreachable,
                PeerHealthState::Closed => return None,
            };
            Some((
                url,
                RelayHealth {
                    state,
                    error: status.error,
                },
            ))
        })
        .collect()
}
