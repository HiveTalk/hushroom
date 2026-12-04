//! Profile cards, the profile beside a DM, and role cards.

use super::*;

impl Application {
    /// Shows someone in the open conversation, or else a Discord friend.
    pub(super) fn show_profile(&mut self, user: String, large: bool) -> Vec<Effect> {
        let (Some(room), Some(member)) = (self.state.selected_room(), self.state.person(&user))
        else {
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
                    let room = self
                        .state
                        .selected
                        .clone()
                        .unwrap_or_else(|| "staircase:profile".to_owned());
                    let profile = Profile {
                        id: target_pk,
                        name,
                        handle: npub,
                        avatar,
                        ..Default::default()
                    };
                    return self.open_profile(room, profile, large);
                }
            }
            let effects = self.show_friend_profile(user.clone(), large);
            if self
                .state
                .profile
                .as_ref()
                .is_some_and(|view| view.profile.id == user)
            {
                return effects;
            }
            return self.show_linked_discord_profile(user, large);
        };
        let member = &member;
        let discord = room.network == Network::Discord;
        let role = match member.role {
            Role::Admin => Some("Admin"),
            Role::Moderator => Some("Moderator"),
            Role::Member => None,
        };
        let profile = Profile {
            id: member.id.clone(),
            name: member.name.clone(),
            // A Discord username comes with the profile.
            handle: if discord {
                String::new()
            } else if room.network == Network::Cordn {
                member.username.clone().unwrap_or_else(|| member.id.clone())
            } else {
                member.id.clone()
            },
            avatar: member.avatar.clone(),
            decoration: member.decoration.clone(),
            style: member.style.clone(),
            presence: member.presence,
            activity: member.activity.clone(),
            activities: member.activities.clone(),
            // Discord's roles come with the profile too.
            roles: role
                .filter(|_| !discord)
                .map(|name| ProfileRole {
                    name: name.into(),
                    color: None,
                })
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let room = room.id.clone();
        self.open_profile(room, profile, large)
    }

    /// Opens a Discord profile named only by its user id, as behind a
    /// `/users/{id}` link. The id stands in as the name until the fetch
    /// fills the card; the open room when it is Discord's is the context
    /// for a server profile, and a DM makes Discord answer with their
    /// main profile when there is no such room.
    fn show_linked_discord_profile(&mut self, user: String, large: bool) -> Vec<Effect> {
        if !self.state.discord_online
            || user.is_empty()
            || !user.bytes().all(|byte| byte.is_ascii_digit())
        {
            return vec![];
        }
        let room = self
            .state
            .selected_room()
            .filter(|room| room.network == Network::Discord)
            .map(|room| room.id.clone())
            .or_else(|| {
                self.state
                    .rooms
                    .iter()
                    .find(|room| room.network == Network::Discord && room.direct)
                    .map(|room| room.id.clone())
            })
            .or_else(|| {
                self.state
                    .rooms
                    .iter()
                    .find(|room| room.network == Network::Discord)
                    .map(|room| room.id.clone())
            });
        let Some(room) = room else {
            return vec![];
        };
        self.open_profile(
            room,
            Profile {
                id: user.clone(),
                name: user,
                ..Default::default()
            },
            large,
        )
    }

    pub(super) fn show_friend_profile(&mut self, user: String, large: bool) -> Vec<Effect> {
        let listed = self
            .state
            .profile
            .iter()
            .chain(&self.state.panel_profile)
            .flat_map(|view| &view.profile.friends)
            .find(|friend| friend.id == user);
        let friend = self.state.friends.iter().find(|friend| friend.id == user);
        let Some(name) = friend
            .map(|friend| &friend.name)
            .or(listed.map(|listed| &listed.name))
        else {
            return vec![];
        };
        let profile = Profile {
            id: user.clone(),
            name: name.clone(),
            avatar: friend
                .and_then(|friend| friend.avatar.clone())
                .or_else(|| listed.and_then(|listed| listed.avatar.clone())),
            presence: friend.and_then(|friend| friend.presence),
            activity: friend.and_then(|friend| friend.activity.clone()),
            activities: friend
                .map(|friend| friend.activities.clone())
                .unwrap_or_default(),
            ..Default::default()
        };
        // Their DM's profile is their own; elsewhere, the open
        // server's, as Discord shows someone clicked there.
        let room = self
            .state
            .rooms
            .iter()
            .find(|room| room.direct && room.person.as_ref() == Some(&user))
            .map(|room| room.id.clone())
            .or_else(|| self.state.selected.clone());
        let Some(room) = room else {
            return vec![];
        };
        self.open_profile(room, profile, large)
    }

    /// Opens a profile card with what Umbra knows, and fetches the rest of a
    /// Discord profile.
    pub(super) fn open_profile(
        &mut self,
        room: String,
        profile: Profile,
        large: bool,
    ) -> Vec<Effect> {
        let fetch = Network::of(&room) == Network::Discord && !self.state.preview;
        let user = profile.id.clone();
        self.state.profile = Some(ProfileView {
            profile,
            large,
            loading: fetch,
            kept: false,
            note: None,
            ..Default::default()
        });
        if fetch {
            vec![Effect::Backend(Command::Discord(DiscordCommand::Profile {
                room,
                user,
                effect: self.state.cosmetics.effects,
                frame: self.state.cosmetics.frames,
            }))]
        } else {
            vec![]
        }
    }

}

/// What a one-to-one DM knows of its other person's profile.
pub(super) fn dm_profile(room: &ChatRoom, person: String) -> Profile {
    Profile {
        name: room.name.clone(),
        // A Discord username comes with the profile.
        handle: if room.network == Network::Discord {
            String::new()
        } else {
            person.clone()
        },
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
