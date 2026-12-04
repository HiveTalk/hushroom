//! A group member's menu, and the dialog that asks before removing them.

use super::*;

impl Application {
    /// What someone's menu offers: [`AppState::person_choices`], and for
    /// an admin of the open group, removing them from it.
    pub fn person_choices(&self, user: &str) -> Vec<MenuChoice> {
        #[allow(unused_mut)]
        let mut choices = self.state.person_choices(user);
        #[cfg(feature = "cordn")]
        if let Some(room) = self.state.selected_room()
            && !room.direct
            && !self.state.preview
            && !self.state.is_cordn_self(user)
            && self
                .state
                .cordn
                .as_ref()
                .is_some_and(|s| s.admin_rooms.contains(&room.id))
            && !choices.contains(&MenuChoice::Kick)
        {
            choices.push(MenuChoice::Kick);
        }
        choices
    }

    /// Someone in the voice channel `place`, as its list shows them.
    pub fn voice_person(&self, place: &str, user: &str) -> Option<&crate::chat::VoicePerson> {
        self.state
            .rooms
            .iter()
            .find(|room| room.id == place && room.voice)?
            .people
            .iter()
            .find(|person| person.id == user)
    }

    /// Opens a member's dialog, which asks before removing them from the
    /// group `place`, when this account is its admin.
    pub(super) fn ask_member(
        &mut self,
        place: String,
        user: String,
        ask: PersonAsk,
    ) -> Vec<Effect> {
        #[cfg(feature = "cordn")]
        if !self.state.preview
            && ask == PersonAsk::Kick
            && !self.state.is_cordn_self(&user)
            && self.state.rooms.iter().any(|r| r.id == place && !r.direct)
            && self
                .state
                .cordn
                .as_ref()
                .is_some_and(|s| s.admin_rooms.contains(&place))
        {
            let name = self
                .state
                .person(&user)
                .map(|person| person.name)
                .unwrap_or_else(|| "this member".into());
            self.state.person_dialog = Some(PersonDialog {
                user,
                name,
                ask,
                saving: false,
                error: None,
                group: place,
            });
            return vec![];
        }
        let _ = (place, user, ask);
        vec![]
    }

    /// Carries out what the person dialog asks for: removing the member
    /// from the group.
    pub(super) fn answer_person(&mut self) -> Vec<Effect> {
        let Some(dialog) = self
            .state
            .person_dialog
            .as_mut()
            .filter(|dialog| !dialog.saving)
        else {
            return vec![];
        };
        dialog.saving = true;
        dialog.error = None;
        match dialog.ask {
            #[cfg(feature = "cordn")]
            PersonAsk::Kick => vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::RemoveMember {
                    room: dialog.group.clone(),
                    member: dialog.user.clone(),
                },
            ))],
            #[cfg(not(feature = "cordn"))]
            PersonAsk::Kick => vec![],
        }
    }
}
