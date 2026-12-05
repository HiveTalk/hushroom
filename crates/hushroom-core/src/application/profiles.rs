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
                    self.open_profile(profile, large);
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
        self.open_profile(profile, large);
        vec![]
    }

    /// Opens a profile card with what Hushroom knows.
    fn open_profile(&mut self, profile: Profile, large: bool) {
        self.state.profile = Some(ProfileView {
            profile,
            large,
            ..Default::default()
        });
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
