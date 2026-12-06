//! What a conversation's header opens: its pinned messages, a search of
//! its messages, and the picker that adds people to it.

use super::*;

/// The most people the picker invites at once.
const ADD_PEOPLE_LIMIT: usize = 100;

/// How many found messages a search lists at first, and how many more each
/// time more are asked for.
const SEARCH_PAGE: usize = 25;

/// A query's words, in lower case.
fn search_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// A message a person wrote, still there, whose text holds each of `words`.
/// Notices are not messages, and a file's name is not searched.
fn holds_every_word(message: &ChatMessage, words: &[String]) -> bool {
    if message.notice.is_some() || message.deleted {
        return false;
    }
    let body = message.body.to_lowercase();
    words.iter().all(|word| body.contains(word.as_str()))
}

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

    /// Searches the selected conversation for messages that hold every word
    /// of `query`, whatever the case. It looks through the messages the
    /// conversation has in memory, which for a Cordn room is all of them, so
    /// nothing is asked of a backend and the results are there at once.
    pub(super) fn search(&mut self, query: String) -> Vec<Effect> {
        let query = query.trim().to_owned();
        let (Some(place), false) = (self.state.search_place(), query.is_empty()) else {
            self.state.search = None;
            return vec![];
        };
        self.state.search = Some(Search {
            place,
            query,
            loading: true,
            ..Search::default()
        });
        self.fill_search(SEARCH_PAGE);
        vec![]
    }

    pub(super) fn more_results(&mut self) -> Vec<Effect> {
        let shown = self.state.search_shown().filter(|search| search.more());
        if let Some(shown) = shown.map(|search| search.results.len()) {
            self.fill_search(shown + SEARCH_PAGE);
        }
        vec![]
    }

    /// The conversation's messages changed: a search showing beside it is
    /// made again, so it never lists what was since edited or deleted.
    pub(super) fn refresh_search(&mut self) {
        let shown = self.state.search_shown().map(|search| search.results.len());
        if let Some(shown) = shown {
            self.fill_search(shown.max(SEARCH_PAGE));
        }
    }

    /// Fills the open search with the newest `show` of the messages it
    /// finds and the count of them all. Until the conversation's messages
    /// have come it stays as it is, loading.
    fn fill_search(&mut self, show: usize) {
        let state = &mut self.state;
        let Some(search) = state.search.as_mut() else {
            return;
        };
        if state.selected.as_deref() != Some(search.place.as_str()) || !state.room_ready {
            return;
        }
        let words = search_words(&search.query);
        let mut found = state
            .messages
            .iter()
            .rev()
            .filter(|message| holds_every_word(message, &words));
        search.results = found
            .by_ref()
            .take(show)
            .map(|message| chat::SearchHit {
                room: search.place.clone(),
                message: (**message).clone(),
            })
            .collect();
        search.next = search.results.len() as u32;
        search.total = search.next + found.count() as u32;
        search.loading = false;
        search.error = None;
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
