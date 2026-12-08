//! Reminders that a calendar event is about to start.
//!
//! They are this device's alone: nothing is sent to the group, and nothing
//! is kept when Hushroom closes. One comes for a timed event that this
//! account answered Going or Maybe to, or posted itself and did not answer
//! Can't go, ten minutes before it starts, or as soon after that as
//! Hushroom knows of it. An event whose start is moved is reminded of
//! again; one that is only reworded is not.
//!
//! Reading a group's events means reading all of its messages, so what is
//! coming up is kept here by group and read again only for a group whose
//! events may have changed.

use std::collections::{HashMap, HashSet};

use hushroom_cordn::chat::calendar::{EventCard, Rsvp};

/// How long before an event starts its reminder comes, in seconds.
pub const LEAD_SECS: u64 = 10 * 60;

/// How often the events coming up are looked at. A test does not wait half
/// a minute for one.
pub const CHECK_EVERY: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// How long after an event, an answer to one or a cancellation arrives its
/// group's events are read again, when that is sooner than the next regular
/// look. Long enough for what arrives together to be read once.
pub const SOON: std::time::Duration = std::time::Duration::from_millis(750);

/// An event this account is to be reminded of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upcoming {
    pub coordinate: String,
    pub title: String,
    /// When it starts, in Unix seconds.
    pub start: u64,
}

/// Whether this account is reminded of an event: a timed one that stands,
/// which it answered Going or Maybe to, or posted and did not turn down.
/// An all-day event has no moment to be reminded before.
pub fn wanted(card: &EventCard, own_pk: &str) -> bool {
    if card.cancelled || card.definition.all_day {
        return false;
    }
    match card.my_status {
        Some(Rsvp::Accepted | Rsvp::Tentative) => true,
        Some(Rsvp::Declined) => false,
        None => card.author.eq_ignore_ascii_case(own_pk),
    }
}

/// What a reminder says: `📅 Meetup starts in 10 minutes`.
pub fn line(title: &str, start: u64, now: u64) -> String {
    let event = super::calendar::event_line(title);
    match start.saturating_sub(now).div_ceil(60) {
        0 => format!("{event} starts now"),
        1 => format!("{event} starts in 1 minute"),
        minutes => format!("{event} starts in {minutes} minutes"),
    }
}

/// The events coming up in every group, and which were reminded of.
#[derive(Default)]
pub struct Reminders {
    /// By group id.
    upcoming: HashMap<String, Vec<Upcoming>>,
    /// The groups whose events have to be read again.
    stale: HashSet<String>,
    /// The reminders given: a group, an event in it, and the start it was
    /// reminded of.
    told: HashSet<(String, String, u64)>,
}

impl Reminders {
    /// Says that a group's events may have changed.
    pub fn touch(&mut self, gid: &str) {
        self.stale.insert(gid.to_owned());
    }

    /// The groups whose events have to be read again, which are from now
    /// on taken as read.
    pub fn take_stale(&mut self) -> Vec<String> {
        let mut stale: Vec<String> = self.stale.drain().collect();
        stale.sort_unstable();
        stale
    }

    /// Takes a group's events as just read: `cards` is all of them, and
    /// empty for a group this account is no longer in.
    pub fn set(&mut self, gid: &str, cards: &[EventCard], own_pk: &str, now: u64) {
        let upcoming: Vec<Upcoming> = cards
            .iter()
            .filter(|card| wanted(card, own_pk))
            .filter_map(|card| {
                let start = u64::try_from(card.definition.start).ok()?;
                (start > now).then(|| Upcoming {
                    coordinate: card.coordinate.clone(),
                    title: card.definition.title.clone(),
                    start,
                })
            })
            .collect();
        if upcoming.is_empty() {
            self.upcoming.remove(gid);
        } else {
            self.upcoming.insert(gid.to_owned(), upcoming);
        }
    }

    /// The events to remind of now, each with its group, soonest first.
    /// None is given twice for the same start.
    pub fn due(&mut self, now: u64) -> Vec<(String, Upcoming)> {
        self.told.retain(|(_, _, start)| *start > now);
        self.upcoming.retain(|_, events| {
            events.retain(|event| event.start > now);
            !events.is_empty()
        });
        let mut due = Vec::new();
        for (gid, events) in &self.upcoming {
            for event in events {
                if event.start - now <= LEAD_SECS
                    && self
                        .told
                        .insert((gid.clone(), event.coordinate.clone(), event.start))
                {
                    due.push((gid.clone(), event.clone()));
                }
            }
        }
        due.sort_by(|a, b| {
            (a.1.start, &a.0, &a.1.coordinate).cmp(&(b.1.start, &b.0, &b.1.coordinate))
        });
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_cordn::chat::calendar::EventDefinition;

    const ME: &str = "aa11";
    const NOW: u64 = 1_800_000_000;

    fn card(name: &str, start: u64) -> EventCard {
        EventCard {
            coordinate: format!("31923:bb22:{name}"),
            author: "bb22".into(),
            id: format!("id-{name}"),
            revision_ids: vec![format!("id-{name}")],
            cursor: 1,
            created_at: 1,
            revised: false,
            cancelled: false,
            definition: EventDefinition {
                d: name.into(),
                kind: 31923,
                all_day: false,
                title: name.into(),
                description: String::new(),
                summary: String::new(),
                location: String::new(),
                image: String::new(),
                links: Vec::new(),
                start: start as i64,
                end: start as i64,
                start_date: String::new(),
                end_date: String::new(),
                start_tzid: String::new(),
                end_tzid: String::new(),
            },
            going: Vec::new(),
            maybe: Vec::new(),
            declined: Vec::new(),
            my_status: Some(Rsvp::Accepted),
        }
    }

    fn titles(due: &[(String, Upcoming)]) -> Vec<&str> {
        due.iter().map(|(_, event)| event.title.as_str()).collect()
    }

    #[test]
    fn an_event_is_reminded_of_when_its_answer_or_its_author_says_so() {
        let going = card("going", NOW + 60);
        assert!(wanted(&going, ME));
        let maybe = EventCard {
            my_status: Some(Rsvp::Tentative),
            ..going.clone()
        };
        assert!(wanted(&maybe, ME));
        let declined = EventCard {
            my_status: Some(Rsvp::Declined),
            ..going.clone()
        };
        assert!(!wanted(&declined, ME));
        // Someone else's event that was not answered is not this
        // account's to be reminded of; its own is.
        let unanswered = EventCard {
            my_status: None,
            ..going.clone()
        };
        assert!(!wanted(&unanswered, ME));
        let own = EventCard {
            author: "AA11".into(),
            ..unanswered.clone()
        };
        assert!(wanted(&own, ME));
        // Its own that it turned down is not.
        let own_declined = EventCard {
            my_status: Some(Rsvp::Declined),
            ..own
        };
        assert!(!wanted(&own_declined, ME));

        let cancelled = EventCard {
            cancelled: true,
            ..going.clone()
        };
        assert!(!wanted(&cancelled, ME));
        let mut all_day = going;
        all_day.definition.all_day = true;
        assert!(!wanted(&all_day, ME));
    }

    #[test]
    fn a_reminder_comes_once_in_the_ten_minutes_before_the_start() {
        let mut reminders = Reminders::default();
        let start = NOW + 3_600;
        reminders.set("g", &[card("Meetup", start)], ME, NOW);

        assert!(reminders.due(NOW).is_empty());
        assert!(reminders.due(start - LEAD_SECS - 1).is_empty());
        assert_eq!(titles(&reminders.due(start - LEAD_SECS)), ["Meetup"]);
        // Not again, at the next look or when the group is read again.
        assert!(reminders.due(start - LEAD_SECS + 30).is_empty());
        reminders.set("g", &[card("Meetup", start)], ME, start - 60);
        assert!(reminders.due(start - 60).is_empty());
        // And not once it has started.
        assert!(reminders.due(start).is_empty());
        assert!(reminders.due(start + 60).is_empty());
    }

    #[test]
    fn an_event_learned_of_late_is_reminded_of_at_once_and_a_started_one_never() {
        let mut reminders = Reminders::default();
        let cards = [
            card("Soon", NOW + 120),
            card("Started", NOW),
            card("Past", NOW - 60),
        ];
        reminders.set("g", &cards, ME, NOW);
        assert_eq!(titles(&reminders.due(NOW)), ["Soon"]);
    }

    #[test]
    fn a_moved_event_is_reminded_of_again_and_a_reworded_one_is_not() {
        let mut reminders = Reminders::default();
        reminders.set("g", &[card("Meetup", NOW + 300)], ME, NOW);
        assert_eq!(reminders.due(NOW).len(), 1);

        let mut reworded = card("Meetup", NOW + 300);
        reworded.definition.title = "Meetup at the usual place".into();
        reminders.set("g", &[reworded], ME, NOW + 10);
        assert!(reminders.due(NOW + 10).is_empty());

        // Moved a day on, and reminded of when that comes.
        let moved = NOW + 86_400;
        reminders.set("g", &[card("Meetup", moved)], ME, NOW + 20);
        assert!(reminders.due(NOW + 20).is_empty());
        assert_eq!(reminders.due(moved - 30).len(), 1);
    }

    #[test]
    fn an_event_that_is_cancelled_turned_down_or_left_behind_is_forgotten() {
        let mut reminders = Reminders::default();
        let start = NOW + 3_600;
        reminders.set("g", &[card("Meetup", start)], ME, NOW);
        let cancelled = EventCard {
            cancelled: true,
            ..card("Meetup", start)
        };
        reminders.set("g", &[cancelled], ME, NOW + 1);
        assert!(reminders.due(start - 60).is_empty());

        reminders.set("g", &[card("Meetup", start)], ME, NOW);
        let declined = EventCard {
            my_status: Some(Rsvp::Declined),
            ..card("Meetup", start)
        };
        reminders.set("g", &[declined], ME, NOW + 1);
        assert!(reminders.due(start - 60).is_empty());

        // A group this account left is read as having no events.
        reminders.set("g", &[card("Meetup", start)], ME, NOW);
        reminders.set("g", &[], ME, NOW + 1);
        assert!(reminders.due(start - 60).is_empty());
    }

    #[test]
    fn the_same_event_in_two_groups_is_two_reminders_soonest_first() {
        let mut reminders = Reminders::default();
        reminders.set("g2", &[card("Later", NOW + 500)], ME, NOW);
        reminders.set(
            "g1",
            &[card("Sooner", NOW + 200), card("Later", NOW + 500)],
            ME,
            NOW,
        );
        let due = reminders.due(NOW);
        assert_eq!(titles(&due), ["Sooner", "Later", "Later"]);
        assert_eq!(due[1].0, "g1");
        assert_eq!(due[2].0, "g2");
    }

    #[test]
    fn a_touched_group_is_read_again_once() {
        let mut reminders = Reminders::default();
        reminders.touch("b");
        reminders.touch("a");
        reminders.touch("b");
        assert_eq!(reminders.take_stale(), ["a", "b"]);
        assert!(reminders.take_stale().is_empty());
    }

    #[test]
    fn a_reminder_says_how_long_until_the_start() {
        assert_eq!(
            line("Meetup", NOW + 600, NOW),
            "📅 Meetup starts in 10 minutes"
        );
        // A look half a minute late still says ten.
        assert_eq!(
            line("Meetup", NOW + 571, NOW),
            "📅 Meetup starts in 10 minutes"
        );
        assert_eq!(
            line("Meetup", NOW + 60, NOW),
            "📅 Meetup starts in 1 minute"
        );
        assert_eq!(line("Meetup", NOW + 1, NOW), "📅 Meetup starts in 1 minute");
        assert_eq!(line("Meetup", NOW, NOW), "📅 Meetup starts now");
    }
}
