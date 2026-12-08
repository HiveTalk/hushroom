//! Calendar events between the runtime and the application: the card a
//! conversation shows for one, the draft its form makes, and the commands
//! that post, change, answer and cancel one.

use super::*;
use crate::calendar_event::{Answer, CalendarEvent, EventForm, EventTime};
use hushroom_cordn::chat::calendar::{self as wire, DraftTiming, EventCard, EventDraft, Rsvp};

/// What stands in the conversation for an event message that breaks the
/// format's rules, and so is not shown as an event.
pub const UNREADABLE_EVENT: &str = "A calendar event that this app could not read.";

/// What a conversation list and a notification say of an event.
pub fn event_line(title: &str) -> String {
    format!("📅 {title}")
}

fn answer_of(status: Rsvp) -> Answer {
    match status {
        Rsvp::Accepted => Answer::Going,
        Rsvp::Tentative => Answer::Maybe,
        Rsvp::Declined => Answer::CantGo,
    }
}

fn status_of(answer: Answer) -> Rsvp {
    match answer {
        Answer::Going => Rsvp::Accepted,
        Answer::Maybe => Rsvp::Tentative,
        Answer::CantGo => Rsvp::Declined,
    }
}

/// The event a filled-in form describes, by this device's clock and in its
/// time zone, or what is wrong with it in words for the form. Everything
/// the send path checks is checked here, so that a form that passes is
/// posted.
pub fn event_draft(form: &EventForm) -> Result<EventDraft, String> {
    draft_of(form, None)
}

/// The same for a form that changes `original`. Where the form still says
/// when the event was, as it was filled in, the event keeps its moments
/// and they are not read back from the clock: an hour that comes twice
/// when the clocks go back would otherwise be read as its first pass, and
/// saving a changed title would move the event.
pub fn event_draft_changing(
    form: &EventForm,
    original: &CalendarEvent,
) -> Result<EventDraft, String> {
    draft_of(form, Some(original))
}

fn draft_of(form: &EventForm, original: Option<&CalendarEvent>) -> Result<EventDraft, String> {
    let zone = || iana_time_zone::get_timezone().unwrap_or_default();
    let untouched = original
        .filter(|event| !event.all_day && !form.all_day)
        .filter(|event| {
            let was = EventForm::of(event);
            [
                (&was.start_date, &form.start_date),
                (&was.start_time, &form.start_time),
                (&was.end_date, &form.end_date),
                (&was.end_time, &form.end_time),
            ]
            .iter()
            .all(|(was, typed)| was.as_str() == typed.trim())
        });
    let timing = match untouched {
        Some(event) => DraftTiming::Timed {
            start: i64::try_from(event.start).unwrap_or(i64::MAX),
            end: event.end.map(|end| i64::try_from(end).unwrap_or(i64::MAX)),
            zone: zone(),
        },
        None => match form.time()? {
            EventTime::AllDay { first, last } => DraftTiming::AllDay { first, last },
            EventTime::Timed { start, end } => DraftTiming::Timed {
                start,
                end,
                zone: zone(),
            },
        },
    };
    let draft = EventDraft {
        title: form.title.clone(),
        description: form.description.clone(),
        location: form.location.clone(),
        link: form.link.clone(),
        image: String::new(),
        timing,
    };
    wire::event_message("draft", &draft)?;
    Ok(draft)
}

/// An event as the application shows it.
pub(super) fn event_view(
    card: &EventCard,
    own_pk: &str,
    profiles: &HashMap<String, ProfileRecord>,
) -> CalendarEvent {
    let definition = &card.definition;
    let names = |status: Rsvp| -> Vec<String> {
        card.answered(status)
            .iter()
            .map(|attendee| {
                if attendee.pubkey.eq_ignore_ascii_case(own_pk) {
                    "You".to_owned()
                } else {
                    display_author(&attendee.pubkey, profiles)
                }
            })
            .collect()
    };
    let seconds = |at: i64| u64::try_from(at).unwrap_or(0);
    let (start, end, first_day, last_day) = if definition.all_day {
        let day = |date: &str| crate::calendar_event::parse_date(date).unwrap_or_default();
        let first = day(&definition.start_date);
        (0, None, first, day(&definition.last_date()).max(first))
    } else {
        let start = seconds(definition.start);
        let end = (definition.end > definition.start).then(|| seconds(definition.end));
        let (first, last) = CalendarEvent::local_days(start, end);
        (start, end, first, last)
    };
    CalendarEvent {
        coordinate: card.coordinate.clone(),
        title: definition.title.clone(),
        description: definition.description.clone(),
        location: definition.location.clone(),
        link: definition.links.first().cloned(),
        all_day: definition.all_day,
        start,
        end,
        first_day,
        last_day,
        edited: card.revised,
        cancelled: card.cancelled,
        own: card.author.eq_ignore_ascii_case(own_pk),
        author: display_author(&card.author, profiles),
        going: names(Rsvp::Accepted),
        maybe: names(Rsvp::Tentative),
        declined: names(Rsvp::Declined),
        mine: card.my_status.map(answer_of),
    }
}

impl Cordn {
    /// Does `work` on a group's calendar off the actor and says so if it
    /// fails. What it posts comes back through the runtime's events, as any
    /// message does, and the conversation is drawn again from those.
    fn calendar_task<F, Fut>(&mut self, room: &str, failed: &'static str, work: F)
    where
        F: FnOnce(Arc<AccountRuntime>, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), RuntimeError>> + Send,
    {
        let Some(gid) = parse_room(room).map(str::to_owned) else {
            return;
        };
        let rt = self.runtime.clone();
        let done_tx = self.done_tx.clone();
        self.tasks.spawn(async move {
            if let Err(e) = work(rt, gid).await {
                let _ = done_tx.send(Done::OperationNotice(Some(format!("{failed}: {e}"))));
            }
        });
    }

    pub(super) fn on_post_event(&mut self, room: String, draft: EventDraft) {
        self.calendar_task(
            &room,
            "Couldn't post the event",
            move |rt, gid| async move { rt.post_event(&gid, &draft).await.map(|_| ()) },
        );
    }

    pub(super) fn on_revise_event(
        &mut self,
        room: String,
        coordinate: String,
        mut draft: EventDraft,
    ) {
        self.calendar_task(
            &room,
            "Couldn't change the event",
            move |rt, gid| async move {
                // The form has no field for a cover picture, so one another app
                // gave the event is carried over and not dropped by the change.
                if draft.image.is_empty()
                    && let Some(card) = rt
                        .calendar(&gid)?
                        .into_iter()
                        .find(|card| card.coordinate == coordinate)
                {
                    draft.image = card.definition.image;
                }
                rt.revise_event(&gid, &coordinate, &draft).await.map(|_| ())
            },
        );
    }

    pub(super) fn on_answer_event(&mut self, room: String, coordinate: String, answer: Answer) {
        self.calendar_task(
            &room,
            "Couldn't send your answer",
            move |rt, gid| async move {
                rt.answer_event(&gid, &coordinate, status_of(answer))
                    .await
                    .map(|_| ())
            },
        );
    }

    pub(super) fn on_cancel_event(&mut self, room: String, coordinate: String) {
        self.calendar_task(
            &room,
            "Couldn't cancel the event",
            move |rt, gid| async move { rt.cancel_event(&gid, &coordinate).await.map(|_| ()) },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_cordn::chat::calendar::{Attendee, EventDefinition};

    fn card(definition: EventDefinition) -> EventCard {
        EventCard {
            coordinate: format!("{}:{}:{}", definition.kind, "a".repeat(64), definition.d),
            author: "a".repeat(64),
            id: "e1".into(),
            revision_ids: vec!["e0".into(), "e1".into()],
            cursor: 2,
            created_at: 100,
            revised: true,
            cancelled: false,
            definition,
            going: vec![
                Attendee {
                    pubkey: "b".repeat(64),
                    cursor: 3,
                },
                Attendee {
                    pubkey: "a".repeat(64),
                    cursor: 4,
                },
            ],
            maybe: vec![],
            declined: vec![],
            my_status: Some(Rsvp::Accepted),
        }
    }

    #[test]
    fn a_form_becomes_a_draft_only_when_it_would_be_posted() {
        let form = EventForm {
            title: "Meetup".into(),
            start_date: "2026-12-24".into(),
            start_time: "18:00".into(),
            end_time: "20:00".into(),
            location: "Room 3".into(),
            link: "https://example.com".into(),
            description: "Bring snacks.".into(),
            ..EventForm::default()
        };
        let draft = event_draft(&form).unwrap();
        assert_eq!(draft.title, "Meetup");
        assert!(matches!(
            draft.timing,
            DraftTiming::Timed { end: Some(_), .. }
        ));
        let all_day = EventForm {
            all_day: true,
            end_date: "2026-12-26".into(),
            ..form.clone()
        };
        assert_eq!(
            event_draft(&all_day).unwrap().timing,
            DraftTiming::AllDay {
                first: "2026-12-24".into(),
                last: Some("2026-12-26".into())
            }
        );
        let refused = |change: &dyn Fn(&mut EventForm)| {
            let mut form = form.clone();
            change(&mut form);
            event_draft(&form).unwrap_err()
        };
        assert!(refused(&|f| f.title.clear()).contains("title"));
        assert!(refused(&|f| f.link = "example.com".into()).contains("link"));
        assert!(refused(&|f| f.start_date = "24 Dec".into()).contains("start date"));
        assert!(refused(&|f| f.end_time = "17:00".into()).contains("after the start"));
    }

    #[test]
    fn a_change_that_leaves_the_time_alone_keeps_the_events_moments() {
        // Thirty seconds past the minute: what the form shows cannot say
        // it, as it cannot say which pass of a repeated hour was meant.
        let start = 1_900_000_830;
        let (first_day, last_day) = CalendarEvent::local_days(start, Some(start + 3_600));
        let event = CalendarEvent {
            title: "Meetup".into(),
            start,
            end: Some(start + 3_600),
            first_day,
            last_day,
            ..Default::default()
        };
        let mut form = EventForm::of(&event);
        form.title = "Meetup, renamed".into();
        let timing = |form: &EventForm| event_draft_changing(form, &event).unwrap().timing;
        assert!(matches!(
            timing(&form),
            DraftTiming::Timed { start: kept, end: Some(end), .. }
                if kept == start as i64 && end == start as i64 + 3_600
        ));
        // A new event from the same form is read from the clock, as typed.
        assert!(matches!(
            event_draft(&form).unwrap().timing,
            DraftTiming::Timed { start: read, .. } if read == start as i64 - 30
        ));
        // And so is a change that touches the time.
        form.end_time.clear();
        assert!(matches!(
            timing(&form),
            DraftTiming::Timed { start: read, end: None, .. } if read == start as i64 - 30
        ));
    }

    #[test]
    fn an_all_day_event_keeps_the_days_its_author_wrote() {
        let tags: Vec<Vec<String>> = [
            ("d", "trip"),
            ("title", "Trip"),
            ("start", "2026-12-30"),
            ("end", "2027-01-03"),
            ("r", "https://example.com/trip"),
        ]
        .iter()
        .map(|(name, value)| vec![(*name).to_owned(), (*value).to_owned()])
        .collect();
        let definition = wire::parse_event(31922, "Pack light.", &tags).unwrap();
        let own = "a".repeat(64);
        let view = event_view(&card(definition), &own, &HashMap::new());
        assert!(view.all_day && view.own && view.edited && !view.cancelled);
        assert_eq!(view.first_day.to_string(), "2026-12-30");
        assert_eq!(view.last_day.to_string(), "2027-01-02");
        assert_eq!((view.start, view.end), (0, None));
        assert_eq!(view.link.as_deref(), Some("https://example.com/trip"));
        assert_eq!(view.description, "Pack light.");
        assert_eq!(view.mine, Some(Answer::Going));
        assert_eq!(view.going.len(), 2);
        assert_eq!(view.going[1], "You");
        // The form for changing it shows the same days, the last one included.
        let form = EventForm::of(&view);
        assert!(form.all_day);
        assert_eq!(form.start_date, "2026-12-30");
        assert_eq!(form.end_date, "2027-01-02");
        assert_eq!(form.link, "https://example.com/trip");
        // To someone else it is not theirs to change.
        let other = event_view(
            &card(wire::parse_event(31922, "", &tags).unwrap()),
            &"c".repeat(64),
            &HashMap::new(),
        );
        assert!(!other.own);
        assert_eq!(event_line(&other.title), "📅 Trip");
    }

    #[test]
    fn a_timed_event_goes_through_its_form_and_back_unchanged() {
        let form = EventForm {
            title: "Meetup".into(),
            start_date: "2026-12-24".into(),
            start_time: "22:00".into(),
            end_date: "2026-12-25".into(),
            end_time: "01:30".into(),
            ..EventForm::default()
        };
        let draft = event_draft(&form).unwrap();
        let (kind, content, tags) = wire::event_message("meet", &draft).unwrap();
        let definition = wire::parse_event(kind, &content, &tags).unwrap();
        let view = event_view(&card(definition), "", &HashMap::new());
        assert!(!view.all_day);
        assert_eq!(view.first_day.to_string(), "2026-12-24");
        assert_eq!(view.last_day.to_string(), "2026-12-25");
        let again = EventForm::of(&view);
        assert_eq!(again, form);
        // One that ends the day it starts leaves the end date empty.
        let same_day = EventForm {
            end_date: String::new(),
            end_time: "23:00".into(),
            ..form
        };
        let (kind, content, tags) =
            wire::event_message("meet", &event_draft(&same_day).unwrap()).unwrap();
        let view = event_view(
            &card(wire::parse_event(kind, &content, &tags).unwrap()),
            "",
            &HashMap::new(),
        );
        assert_eq!(EventForm::of(&view), same_day);
    }
}
