//! The account's snapshot: what the application model needs to know about the
//! account besides its rooms, rebuilt from the store whenever it changes.

use super::*;

impl Cordn {
    pub(super) fn snapshot(&self) -> CordnSnapshot {
        let profiles = self.profile_map();
        let pk = self.runtime.pubkey_hex();
        let own_profile = profiles.get(&pk);
        let groups = self.runtime.store_group_infos().unwrap_or_default();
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
        let profile_cards = profiles
            .values()
            .filter_map(|p| {
                let card = CordnProfileCard::of(&p.details)?;
                Some((p.pubkey.to_ascii_lowercase(), card))
            })
            .collect();
        contacts.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.detail.cmp(&b.detail))
        });

        let coordinators: Vec<CordnCoordinator> = self
            .runtime
            .store_coordinators()
            .unwrap_or_default()
            .into_iter()
            .map(|c| CordnCoordinator {
                key_packages: self.key_packages.get(&c.pubkey).cloned(),
                removal: self
                    .runtime
                    .coordinator_purge_impact(&c.pubkey)
                    .unwrap_or_default(),
                ..coordinator_summary(&c)
            })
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

        let sent_join_requests = self
            .runtime
            .store_sent_join_requests()
            .unwrap_or_default();

        let folders = self.runtime.store_folders().unwrap_or_default();
        let mut room_details: HashMap<String, CordnRoomDetails> = groups
            .iter()
            .map(|g| {
                let label = coordinators
                    .iter()
                    .find(|c| c.pubkey.eq_ignore_ascii_case(&g.coordinator_pubkey))
                    .map(|c| c.label.clone())
                    .unwrap_or_default();
                let details = CordnRoomDetails {
                    gid: g.gid.clone(),
                    coordinator: g.coordinator_pubkey.clone(),
                    coordinator_label: label,
                    created_at: as_seconds(g.created_at),
                    epoch: g.epoch,
                    join_epoch: g.join_epoch,
                    last_cursor: g.last_cursor,
                    fetch_cursor: g.fetch_cursor,
                    status: g.status.clone(),
                    admins: g
                        .metadata
                        .as_ref()
                        .map(|m| m.admin_pubkeys.clone())
                        .unwrap_or_default(),
                    unread_from: g.behind_cursor,
                    sync_notices: 0,
                    icon: g.metadata.as_ref().and_then(|m| m.icon.clone()),
                    picture: g.metadata.as_ref().and_then(|m| m.image_url.clone()),
                    auto_approve: folders.auto_admit_of(&g.gid),
                    greet: folders.greet_of(&g.gid),
                    greet_text: folders.greet_text_of(&g.gid).to_owned(),
                    own_name: g
                        .metadata
                        .as_ref()
                        .and_then(|m| own_group_name(&m.name)),
                };
                (room_id(&g.gid), details)
            })
            .collect();

        let notice_counts = self
            .runtime
            .store_message_prefix_counts(hushroom_cordn::runtime::UNREADABLE_EVENT_PREFIX)
            .unwrap_or_default();
        let call_msgs = self
            .runtime
            .store_messages_of_kind(KIND_CALL)
            .unwrap_or_default();
        let mut active_calls: HashMap<String, CallAnnouncement> = HashMap::new();
        for g in &groups {
            let rid = room_id(&g.gid);
            if let Some(&count) = notice_counts.get(&g.gid)
                && let Some(details) = room_details.get_mut(&rid)
            {
                details.sync_notices = count;
            }
            if let Some(calls) = call_msgs.get(&g.gid) {
                for call in calls.iter().rev() {
                    if let Some(ann) = CallAnnouncement::decode(KIND_CALL, &call.tags) {
                        if ann.status == CallStatus::Live {
                            active_calls.insert(rid, ann);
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
            room_details,
            contacts,
            profile_cards,
            welcomes,
            join_requests,
            sent_join_requests,
            answered_join_requests: self
                .runtime
                .answered_join_requests_count()
                .unwrap_or(0),
            group_links: self.group_links.clone(),
            folders: self.runtime.store_folders().unwrap_or_default(),
            petnames: Arc::new(
                self.runtime
                    .store_petnames()
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
            ),
            multi_device_enabled: md_cfg.enabled,
            multi_device_configured: !md_cfg.eph_hex.is_empty(),
            multi_device_last_synced: md_cfg.last_synced_at,
            multi_device_stopped: md_cfg.enabled
                && self.runtime.md_sync_stopped().ok().flatten().is_some(),
            multi_device_stopped_unshown: md_cfg
                .enabled
                .then(|| self.runtime.md_sync_stopped_unshown().ok().flatten())
                .flatten(),
            multi_device_dev_mode: md_cfg.dev_mode,
            multi_device_dev: md_cfg
                .dev_mode
                .then(|| self.runtime.md_dev_info().ok())
                .flatten(),
            md_health: self.md_health.clone(),
            md_health_running: self.md_health_running,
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
            own_banner: own_profile.and_then(|p| p.details.banner.clone()),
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

/// A group's creation time in seconds. The store holds it in milliseconds
/// for a group made on this device or joined by invitation, and in seconds
/// for one that came another way.
fn as_seconds(stamp: i64) -> i64 {
    if stamp >= 100_000_000_000 {
        stamp / 1000
    } else {
        stamp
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

#[cfg(test)]
mod tests {
    use super::as_seconds;

    #[test]
    fn a_creation_time_in_milliseconds_or_seconds_is_read_as_seconds() {
        assert_eq!(as_seconds(1_796_600_000_123), 1_796_600_000);
        assert_eq!(as_seconds(1_796_600_000), 1_796_600_000);
        assert_eq!(as_seconds(0), 0);
    }
}
