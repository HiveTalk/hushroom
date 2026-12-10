//! Profile cards, and the profile beside a DM.

use super::*;

impl Application {
    /// Shows someone in the open conversation, or else someone Cordn knows
    /// or can address.
    pub(super) fn show_profile(&mut self, user: String, large: bool) -> Vec<Effect> {
        let (Some(_), Some(member)) = (self.state.selected_room(), self.state.person(&user)) else {
            #[cfg(feature = "cordn")]
            if let Some(sc) = &self.state.cordn {
                let target_pk = crate::cordn_chat::parse_user_target(&user)
                    .map(|(pk, _)| pk)
                    .unwrap_or_else(|| user.clone());
                let known = sc
                    .contacts
                    .iter()
                    .find(|c| c.id.eq_ignore_ascii_case(&target_pk));
                if known.is_some() || crate::cordn_chat::is_user_target(&user) {
                    let npub = known
                        .map(|c| c.detail.clone())
                        .or_else(|| {
                            crate::cordn_chat::user_mention_uri(&target_pk, None)
                                .strip_prefix("nostr:")
                                .map(str::to_owned)
                        })
                        .unwrap_or_else(|| target_pk.clone());
                    let name = known
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| npub.clone());
                    let avatar = known.and_then(|c| c.avatar.clone());
                    let profile = Profile {
                        id: target_pk,
                        name,
                        handle: npub,
                        avatar,
                        ..Default::default()
                    };
                    return self.open_profile(profile, large);
                }
            }
            return vec![];
        };
        let member = &member;
        let role = match member.role {
            Role::Admin => Some("Admin"),
            Role::Moderator => Some("Moderator"),
            Role::Member => None,
        };
        let profile = Profile {
            id: member.id.clone(),
            name: member.name.clone(),
            handle: member.username.clone().unwrap_or_else(|| member.id.clone()),
            avatar: member.avatar.clone(),
            decoration: member.decoration.clone(),
            style: member.style.clone(),
            presence: member.presence,
            activity: member.activity.clone(),
            activities: member.activities.clone(),
            roles: role
                .map(|name| ProfileRole {
                    name: name.into(),
                    color: None,
                })
                .into_iter()
                .collect(),
            ..Default::default()
        };
        self.open_profile(profile, large)
    }

    /// Opens a profile card with what Hushroom knows, and asks Cordn which
    /// groups the person shares with this account.
    fn open_profile(&mut self, mut profile: Profile, large: bool) -> Vec<Effect> {
        self.fill_profile_card(&mut profile);
        let mut effects = Vec::new();
        let groups = if self.state.preview {
            let rooms = rooms_with_member(
                &profile.id,
                self.state.rooms.iter().map(|room| {
                    let members = preview_members(&room.id).into_iter().map(|m| m.id);
                    (room.id.clone(), members.collect())
                }),
            );
            Some(self.common_groups(&rooms))
        } else {
            #[cfg(feature = "cordn")]
            if self.state.cordn.is_some() && !self.state.is_cordn_self(&profile.id) {
                effects.push(Effect::Backend(Command::Cordn(
                    chat::CordnCommand::LookUpPerson {
                        pubkey: profile.id.clone(),
                    },
                )));
            }
            None
        };
        self.state.profile = Some(ProfileView {
            profile,
            large,
            groups,
        });
        effects
    }

    /// Puts what the person's Nostr profile says about them on their card:
    /// their about, NIP-05 address and banner.
    fn fill_profile_card(&self, profile: &mut Profile) {
        if self.state.preview {
            if let Some((about, nip05, banner)) = preview_card(&profile.id) {
                profile.bio = about.to_owned();
                profile.nip05 = nip05.map(str::to_owned);
                profile.banner = banner.map(str::to_owned);
            }
            return;
        }
        #[cfg(feature = "cordn")]
        if let Some(card) = self
            .state
            .cordn
            .as_ref()
            .and_then(|sc| sc.profile_cards.get(&profile.id.to_ascii_lowercase()))
        {
            profile.bio = card.about.clone();
            profile.nip05 = card.nip05.clone();
            profile.banner = card.banner.clone();
        }
    }

    /// Brings the open card up to date with the account's snapshot, which
    /// has their profile once it's fetched.
    #[cfg(feature = "cordn")]
    pub(super) fn refresh_profile_card(&mut self) {
        let Some(mut view) = self.state.profile.take() else {
            return;
        };
        self.fill_profile_card(&mut view.profile);
        self.state.profile = Some(view);
    }

    /// Keeps the groups Cordn found someone in, if their card is still open.
    #[cfg(feature = "cordn")]
    pub(super) fn common_groups_found(&mut self, person: &str, rooms: &[String]) {
        let open = self
            .state
            .profile
            .as_ref()
            .is_some_and(|view| view.profile.id.eq_ignore_ascii_case(person));
        if open {
            let groups = self.common_groups(rooms);
            if let Some(view) = &mut self.state.profile {
                view.groups = Some(groups);
            }
        }
    }

    /// The groups of `rooms` as the card lists them: in the room list's
    /// order, without DMs, and without rooms that aren't listed.
    pub(super) fn common_groups(&self, rooms: &[String]) -> Vec<CommonGroup> {
        self.state
            .rooms
            .iter()
            .filter(|room| !room.direct && rooms.contains(&room.id))
            .map(|room| {
                let mut group = CommonGroup {
                    room: room.id.clone(),
                    name: room.name.clone(),
                    voice: room.voice,
                    ..Default::default()
                };
                if self.state.preview {
                    group.description = preview_description(&room.id).to_owned();
                }
                #[cfg(feature = "cordn")]
                if let Some(sc) = &self.state.cordn {
                    if let Some(description) = sc.room_descriptions.get(&room.id) {
                        group.description = description.trim().to_owned();
                    }
                    if let Some(details) = sc.room_details.get(&room.id) {
                        group.picture = details.picture_url().map(str::to_owned);
                        group.mark = details.mark();
                    }
                }
                group
            })
            .collect()
    }

    /// Keeps the profile beside a one-to-one DM to the open DM's other
    /// person.
    pub(super) fn show_panel_profile(&mut self) {
        let room = self.state.one_to_one().filter(|_| self.state.profile_panel);
        let Some((room, person)) = room.and_then(|room| Some((room, room.person.clone()?))) else {
            self.state.panel_profile = None;
            return;
        };
        if self
            .state
            .panel_profile
            .as_ref()
            .is_some_and(|view| view.profile.id == person)
        {
            return;
        }
        let profile = dm_profile(room, person);
        self.state.panel_profile = Some(ProfileView {
            profile,
            large: false,
            ..Default::default()
        });
    }
}

/// What a one-to-one DM knows of its other person's profile.
fn dm_profile(room: &ChatRoom, person: String) -> Profile {
    Profile {
        name: room.name.clone(),
        handle: person.clone(),
        avatar: room.avatar.clone(),
        decoration: room.decoration.clone(),
        style: room.style.clone(),
        presence: room.presence,
        activity: room.activity.clone(),
        activities: room.activities.clone(),
        id: person,
        ..Default::default()
    }
}
