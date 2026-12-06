//! What a conversation's header opens: its pinned messages, a search of
//! its messages, and the picker that adds people to it.

use super::*;

/// The most people the picker invites at once.
const ADD_PEOPLE_LIMIT: usize = 100;

/// How many found messages a search lists at first, and how many more each
/// time more are asked for.
const SEARCH_PAGE: usize = 25;

/// A message a person wrote, still there, whose text holds each of `words`.
/// Notices are not messages, and a file's name is not searched.
fn holds_every_word(message: &ChatMessage, words: &[String]) -> bool {
    message.notice.is_none()
        && !message.deleted
        && crate::message_search::holds(&message.body, words)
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

    /// Searches for messages that hold every word of `query`, whatever the
    /// case: in the selected conversation, or in all of them when
    /// [`Action::SearchEverywhere`] asked for that.
    ///
    /// The selected conversation's messages are in memory, which for a
    /// Cordn room is all of them, so its results are there at once and
    /// nothing is asked of a backend. The others are read by the backend,
    /// which answers with [`Event::SearchResults`].
    pub(super) fn search(&mut self, query: String) -> Vec<Effect> {
        let query = query.trim().to_owned();
        let was = self.state.search.take();
        let was_everywhere = was.as_ref().is_some_and(|search| search.everywhere);
        let (Some(place), false) = (self.state.search_place(), query.is_empty()) else {
            // A pass still reading is for nobody now.
            return if was_everywhere {
                self.ask_everywhere(String::new(), 0)
            } else {
                vec![]
            };
        };
        if self.search_everywhere && self.state.searches_everywhere() {
            let asked = SEARCH_PAGE as u32;
            // What the last query found stays until this one answers, so
            // the list does not empty between one letter and the next.
            let before = was.filter(|search| search.everywhere).unwrap_or_default();
            self.state.search = Some(Search {
                place,
                everywhere: true,
                asked,
                query: query.clone(),
                loading: true,
                error: None,
                ..before
            });
            return self.ask_everywhere(query, asked);
        }
        self.state.search = Some(Search {
            place,
            query,
            loading: true,
            ..Search::default()
        });
        self.fill_search(SEARCH_PAGE);
        if was_everywhere {
            self.ask_everywhere(String::new(), 0)
        } else {
            vec![]
        }
    }

    /// Has searches look in every conversation, or only in the selected
    /// one, and makes the search that is showing again.
    pub(super) fn search_everywhere(&mut self, everywhere: bool) -> Vec<Effect> {
        self.search_everywhere = everywhere;
        match self.state.search_shown().map(|search| search.query.clone()) {
            Some(query) => self.search(query),
            None => vec![],
        }
    }

    /// Asks the backend to read every conversation for `query` and answer
    /// with the newest `limit` it finds. An empty query asks for nothing
    /// and ends a pass that is still reading.
    fn ask_everywhere(&self, query: String, limit: u32) -> Vec<Effect> {
        #[cfg(feature = "cordn")]
        {
            vec![Effect::Backend(Command::Cordn(
                crate::chat::CordnCommand::Search { query, limit },
            ))]
        }
        #[cfg(not(feature = "cordn"))]
        {
            let _ = (query, limit);
            vec![]
        }
    }

    pub(super) fn more_results(&mut self) -> Vec<Effect> {
        let Some(shown) = self.state.search_shown().filter(|search| search.more()) else {
            return vec![];
        };
        if !shown.everywhere {
            let show = shown.results.len() + SEARCH_PAGE;
            self.fill_search(show);
            return vec![];
        }
        let (query, asked) = (shown.query.clone(), shown.asked + SEARCH_PAGE as u32);
        if let Some(search) = self.state.search.as_mut() {
            search.asked = asked;
            search.loading = true;
        }
        self.ask_everywhere(query, asked)
    }

    /// What the backend found in every conversation, or why it could not
    /// read them. An answer to a query or a count no longer asked for is
    /// dropped.
    pub(super) fn search_came(
        &mut self,
        query: String,
        limit: u32,
        result: Result<(Vec<chat::SearchHit>, u32), String>,
    ) {
        let waiting = self.state.search.as_mut().filter(|search| {
            search.everywhere && search.query == query && search.asked == limit
        });
        let Some(search) = waiting else {
            return;
        };
        search.loading = false;
        match result {
            Ok((hits, total)) => {
                search.next = hits.len() as u32;
                search.results = hits;
                search.total = total;
                search.error = None;
                // The open conversation may have changed since the backend read it.
                self.settle_found_here();
            }
            // What was found before is not what this query finds.
            Err(error) => {
                search.results.clear();
                search.next = 0;
                search.total = 0;
                search.error = Some(error);
            }
        }
    }

    /// The conversation's messages changed: a search showing beside it is
    /// made again, so it never lists what was since edited or deleted.
    pub(super) fn refresh_search(&mut self) {
        let Some(shown) = self.state.search_shown() else {
            return;
        };
        if shown.everywhere {
            self.settle_found_here();
        } else {
            let show = shown.results.len().max(SEARCH_PAGE);
            self.fill_search(show);
        }
    }

    /// Brings what a search of every conversation found in the selected one
    /// up to that conversation as it is now: a message that is no longer
    /// there, or no longer holds the words, is taken out, and one that was
    /// edited and still holds them says what it says now. The other
    /// conversations are as the backend last read them.
    fn settle_found_here(&mut self) {
        let state = &mut self.state;
        let (Some(search), Some(here)) = (state.search.as_mut(), state.selected.as_deref()) else {
            return;
        };
        // Only a timeline that is whole says a message is gone.
        if !search.everywhere || !state.room_ready || state.detached {
            return;
        }
        let words = crate::message_search::words(&search.query);
        let before = search.results.len();
        search.results.retain_mut(|hit| {
            if hit.room != here {
                return true;
            }
            let now = state
                .messages
                .iter()
                .find(|message| message.item == hit.message.item)
                .filter(|message| holds_every_word(message, &words));
            if let Some(now) = now {
                hit.message.body.clone_from(&now.body);
                hit.message.edited = now.edited;
            }
            now.is_some()
        });
        let gone = (before - search.results.len()) as u32;
        search.next = search.results.len() as u32;
        search.total = search.total.saturating_sub(gone);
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
        let words = crate::message_search::words(&search.query);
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
