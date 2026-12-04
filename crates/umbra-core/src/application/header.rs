//! What a conversation's header opens: its pinned messages, a search of
//! its messages, and the picker that adds people to it.

use super::*;

/// The most people the picker invites at once.
const ADD_PEOPLE_LIMIT: usize = 100;

impl Application {
    pub(super) fn show_pins(&mut self, shown: bool) -> Vec<Effect> {
        self.state.pins = None;
        let Some(room) = self
            .state
            .conversation_that(|can| can.pins)
            // A forum's messages are its posts'.
            .filter(|room| shown && !room.forum)
            .map(|room| room.id.clone())
        else {
            return vec![];
        };
        self.state.add_people = None;
        self.state.pins = Some(Pins {
            room: room.clone(),
            messages: None,
        });
        #[cfg(feature = "cordn")]
        {
            vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::Pins { room },
            ))]
        }
        #[cfg(not(feature = "cordn"))]
        {
            vec![]
        }
    }

    pub(super) fn pins_came(&mut self, room: String, result: Result<Vec<ChatMessage>, String>) {
        if let Some(pins) = self.state.pins.as_mut().filter(|pins| pins.room == room) {
            pins.messages = Some(result);
        }
    }

    pub(super) fn search(&mut self, query: String) -> Vec<Effect> {
        let query = query.trim().to_owned();
        let (Some(place), false) = (self.state.search_place(), query.is_empty()) else {
            self.state.search = None;
            return vec![];
        };
        // No backend searches yet: the panel opens, and nothing fills it.
        self.state.search = Some(Search {
            place,
            query,
            loading: true,
            ..Search::default()
        });
        vec![]
    }

    pub(super) fn open_add_people(&mut self) -> Vec<Effect> {
        let room = self
            .state
            .selected_room()
            .filter(|_| !self.state.preview)
            .map(|room| room.id.clone());
        if let Some(room) = room {
            self.state.pins = None;
            self.state.add_people = Some(AddPeople {
                room,
                ..AddPeople::default()
            });
        }
        vec![]
    }

    pub(super) fn choose_person(&mut self, user: String) -> Vec<Effect> {
        let Some(picker) = self
            .state
            .add_people
            .as_mut()
            .filter(|picker| !picker.adding)
        else {
            return vec![];
        };
        if let Some(index) = picker.chosen.iter().position(|chosen| chosen == &user) {
            picker.chosen.remove(index);
        } else if picker.chosen.len() < ADD_PEOPLE_LIMIT {
            picker.chosen.push(user);
        }
        picker.error = None;
        vec![]
    }

    /// Invites those chosen to the room.
    pub(super) fn add_people(&mut self) -> Vec<Effect> {
        let Some(picker) = self
            .state
            .add_people
            .as_mut()
            .filter(|picker| !picker.adding && !picker.chosen.is_empty())
        else {
            return vec![];
        };
        picker.adding = true;
        picker.error = None;
        #[cfg(feature = "cordn")]
        {
            vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::InviteMembers {
                    room: picker.room.clone(),
                    targets: picker.chosen.clone(),
                },
            ))]
        }
        #[cfg(not(feature = "cordn"))]
        {
            vec![]
        }
    }

    /// A group made opens once the DM list has it.
    pub(super) fn group_changed(&mut self, result: Result<String, String>) {
        match result {
            Ok(room) => {
                if self.state.add_people.take().is_some()
                    && self.state.selected.as_ref() != Some(&room)
                {
                    self.pending_open = Some(room);
                }
            }
            Err(error) => match &mut self.state.add_people {
                Some(picker) => {
                    picker.adding = false;
                    picker.error = Some(error);
                }
                None => self.state.notice = Some(error),
            },
        }
    }
}
