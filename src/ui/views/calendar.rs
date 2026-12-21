//! Calendar events on screen: the card a conversation shows for one, the
//! form one is written in, the question asked before one is cancelled, and
//! the Events tab of the members pane.
//!
//! The form's state is kept here and in the store, not in the application:
//! what it sends is one command, and nothing else needs to know it is open.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, div, prelude::*, px,
    rems,
};
use hushroom_core::{
    application::Action,
    calendar_event::{Answer, CalendarEvent, EventForm, parse_date, parse_time},
    chat::{self, ChatMessage, CordnCommand},
    clock,
};
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, Sizable};
use kit::text::{Input, InputState};
use kit::ui::{
    AlertDialog, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, DatePicker, Dialog,
    Select, SimpleDate, Switch, Textarea,
};

use crate::ui::{store::HushroomStore, theme::HushroomPalette};

/// The event form's text fields. They live as long as the window does and
/// are filled each time the form opens.
pub struct EventInputs {
    pub title: Entity<InputState>,
    pub location: Entity<InputState>,
    pub link: Entity<InputState>,
    pub description: Entity<InputState>,
}

impl EventInputs {
    pub fn new(cx: &mut App) -> Self {
        let mut input = |placeholder: &'static str, multiline: bool| {
            cx.new(|cx| {
                let mut state = InputState::new(cx);
                state.placeholder = placeholder.into();
                if multiline {
                    state.multiline = true;
                    state.min_rows = 1;
                }
                state
            })
        };
        Self {
            title: input("What is happening", false),
            location: input("Where", false),
            link: input("https://…", false),
            description: input("Anything else people should know", true),
        }
    }

    fn fill(&self, form: &EventForm, cx: &mut App) {
        for (input, text) in [
            (&self.title, &form.title),
            (&self.location, &form.location),
            (&self.link, &form.link),
            (&self.description, &form.description),
        ] {
            input.update(cx, |state, cx| state.set_content(text.clone(), cx));
        }
    }

    fn read(&self, when: &EventWhen, cx: &App) -> EventForm {
        let text = |input: &Entity<InputState>| input.read(cx).content.to_string();
        let (start_date, start_time, end_date, end_time) = when.fields();
        EventForm {
            title: text(&self.title),
            all_day: when.all_day,
            start_date,
            start_time,
            end_date,
            end_time,
            location: text(&self.location),
            link: text(&self.link),
            description: text(&self.description),
        }
    }
}

/// When the event in the form is, as its pickers have it. A timed event
/// and an all-day one each keep their own end, so that switching between
/// the two loses neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventWhen {
    pub all_day: bool,
    pub start_date: NaiveDate,
    pub start_time: NaiveTime,
    /// A timed event says when it ends.
    pub ends: bool,
    pub end_date: NaiveDate,
    pub end_time: NaiveTime,
    /// An all-day event covers more than one day, through `last_day`.
    pub several_days: bool,
    pub last_day: NaiveDate,
}

const HOUR: TimeDelta = TimeDelta::hours(1);

impl EventWhen {
    /// For a new event: from the next full hour after `now`, for an hour.
    pub fn starting(now: NaiveDateTime) -> Self {
        let start = now.date().and_hms_opt(now.hour(), 0, 0).unwrap_or(now) + HOUR;
        let end = start + HOUR;
        Self {
            all_day: false,
            start_date: start.date(),
            start_time: start.time(),
            ends: true,
            end_date: end.date(),
            end_time: end.time(),
            several_days: false,
            last_day: start.date().succ_opt().unwrap_or(start.date()),
        }
    }

    /// For an event that exists, from the fields its form is filled with.
    /// What they do not say is taken from a new event's at `now`.
    pub fn of(form: &EventForm, now: NaiveDateTime) -> Self {
        let new = Self::starting(now);
        let start_date = parse_date(&form.start_date).unwrap_or(new.start_date);
        let start_time = parse_time(&form.start_time).unwrap_or(new.start_time);
        let after = start_date.and_time(start_time) + HOUR;
        let end_date = parse_date(&form.end_date);
        let end_time = parse_time(&form.end_time);
        Self {
            all_day: form.all_day,
            start_date,
            start_time,
            ends: !form.all_day && end_time.is_some(),
            end_date: match (end_date, end_time) {
                (Some(date), _) if !form.all_day => date,
                (None, Some(_)) => start_date,
                _ => after.date(),
            },
            end_time: end_time.unwrap_or(after.time()),
            several_days: form.all_day && end_date.is_some_and(|last| last > start_date),
            last_day: end_date
                .filter(|last| form.all_day && *last > start_date)
                .or(start_date.succ_opt())
                .unwrap_or(start_date),
        }
    }

    /// The four fields the form's reader takes: the start's date and time,
    /// and the end's. An end on the day of the start names no date, which
    /// is how the form of an event that exists is filled, so that one left
    /// alone reads as unchanged.
    pub fn fields(&self) -> (String, String, String, String) {
        let date = |date: NaiveDate| date.format("%Y-%m-%d").to_string();
        let time = |time: NaiveTime| time.format("%H:%M").to_string();
        if self.all_day {
            let last =
                (self.several_days && self.last_day > self.start_date).then(|| date(self.last_day));
            return (
                date(self.start_date),
                String::new(),
                last.unwrap_or_default(),
                String::new(),
            );
        }
        let (end_date, end_time) = if self.ends {
            let other_day = (self.end_date != self.start_date).then(|| date(self.end_date));
            (other_day.unwrap_or_default(), time(self.end_time))
        } else {
            (String::new(), String::new())
        };
        (
            date(self.start_date),
            time(self.start_time),
            end_date,
            end_time,
        )
    }

    /// Moves the start, and the end with it, so that the event stays as
    /// long as it was.
    pub fn set_start(&mut self, date: NaiveDate, time: NaiveTime) {
        let days = date - self.start_date;
        let moved = date.and_time(time) - self.start_date.and_time(self.start_time);
        let end = self.end_date.and_time(self.end_time) + moved;
        (self.start_date, self.start_time) = (date, time);
        (self.end_date, self.end_time) = (end.date(), end.time());
        self.last_day += days;
    }

    /// Says whether a timed event has an end. One that is switched on is
    /// put an hour after the start if it was not after it.
    pub fn set_ends(&mut self, ends: bool) {
        self.ends = ends;
        let start = self.start_date.and_time(self.start_time);
        if ends && self.end_date.and_time(self.end_time) <= start {
            let end = start + HOUR;
            (self.end_date, self.end_time) = (end.date(), end.time());
        }
    }

    /// Says whether an all-day event covers more than one day.
    pub fn set_several_days(&mut self, several: bool) {
        self.several_days = several;
        if several && self.last_day <= self.start_date {
            self.last_day = self.start_date.succ_opt().unwrap_or(self.start_date);
        }
    }
}

/// How wide the form's hour and minute lists are. A list's box holds its
/// padding, its arrow and the gap between them, 50 pixels at the size the
/// form uses, and has to leave room for the widest thing it names, `12 PM`
/// and `00`: a box too narrow for that shows `…` whatever is chosen. With
/// the day's box of 240 and two gaps of 8, the row comes to 428, inside the
/// 430 a dialog's body has.
const HOUR_LIST_WIDTH: f32 = 98.0;
const MINUTE_LIST_WIDTH: f32 = 74.0;

/// The minutes the form offers: every fifth, and the one `chosen` when an
/// event made elsewhere is at another.
pub fn minute_choices(chosen: u32) -> Vec<u32> {
    let mut minutes: Vec<u32> = (0..60).step_by(5).collect();
    if chosen < 60 && !minutes.contains(&chosen) {
        minutes.push(chosen);
        minutes.sort_unstable();
    }
    minutes
}

/// An hour of the day as the form's list names it.
pub fn hour_label(hour: u32, twelve_hour: bool) -> String {
    if !twelve_hour {
        return format!("{hour:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    match hour % 12 {
        0 => format!("12 {half}"),
        hour => format!("{hour} {half}"),
    }
}

fn simple_date(date: NaiveDate) -> SimpleDate {
    SimpleDate::new(date.year(), date.month() as u8, date.day() as u8)
}

fn naive_date(date: SimpleDate) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year, date.month.into(), date.day.into())
}

/// The event form while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenEventForm {
    pub room: String,
    /// The event being changed, or none for a new one.
    pub original: Option<Arc<CalendarEvent>>,
    pub when: EventWhen,
    /// What was wrong with the form when it was last sent.
    pub error: Option<String>,
    /// Which opening of the form this is: its pickers are named by it, so
    /// that one opening does not start on the month another was left at.
    pub serial: u64,
}

/// An event its author asked to cancel, until they confirm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventToCancel {
    pub room: String,
    pub coordinate: String,
    pub title: String,
}

fn now() -> u64 {
    clock::now_ms() / 1000
}

impl HushroomStore {
    /// Opens the form in `room`: empty and starting at the next hour for a
    /// new event, or holding `event` to change it.
    pub fn open_event_form(
        &mut self,
        room: String,
        event: Option<&Arc<CalendarEvent>>,
        cx: &mut Context<Self>,
    ) {
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let now = chrono::Local::now().naive_local();
        let (form, when) = match event {
            Some(event) => {
                let form = EventForm::of(event);
                let when = EventWhen::of(&form, now);
                (form, when)
            }
            None => (EventForm::default(), EventWhen::starting(now)),
        };
        self.event_inputs.fill(&form, cx);
        self.composer_plus_open = false;
        self.event_form = Some(OpenEventForm {
            room,
            original: event.cloned(),
            when,
            error: None,
            serial: OPENED.fetch_add(1, Ordering::Relaxed),
        });
        cx.notify();
    }

    /// Opens the form in `room` for a new event on `day`, at the hour a
    /// new event would start today.
    pub fn open_event_form_on(&mut self, room: String, day: NaiveDate, cx: &mut Context<Self>) {
        self.open_event_form(room, None, cx);
        let now = chrono::Local::now().naive_local();
        if let Some(open) = &mut self.event_form
            && day > now.date()
        {
            // In the day's last hour the next full hour would be the day
            // after.
            let hour = now.time().hour().min(22);
            let at = day.and_hms_opt(hour, 0, 0).unwrap_or(now);
            open.when = EventWhen::starting(at);
        }
        cx.notify();
    }

    pub fn close_event_form(&mut self, cx: &mut Context<Self>) {
        if self.event_form.take().is_some() {
            cx.notify();
        }
    }

    /// Changes when the open form's event is, from one of its pickers.
    pub fn change_event_time(
        &mut self,
        change: impl FnOnce(&mut EventWhen),
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.event_form {
            change(&mut open.when);
            open.error = None;
        }
        cx.notify();
    }

    /// Posts what the form holds, or says in the form what is wrong with it
    /// and leaves it open.
    pub fn send_event_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.event_form.clone() else {
            return;
        };
        let form = self.event_inputs.read(&open.when, cx);
        let draft = match &open.original {
            Some(original) => chat::event_draft_changing(&form, original),
            None => chat::event_draft(&form),
        };
        match draft {
            Ok(draft) => {
                self.event_form = None;
                self.cordn_cmd(
                    match open.original {
                        Some(original) => CordnCommand::ReviseEvent {
                            room: open.room,
                            coordinate: original.coordinate.clone(),
                            draft,
                        },
                        None => CordnCommand::PostEvent {
                            room: open.room,
                            draft,
                        },
                    },
                    cx,
                );
            }
            Err(error) => {
                if let Some(open) = &mut self.event_form {
                    open.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    /// Cancels the event the author was asked about.
    pub fn cancel_asked_event(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.event_to_cancel.take() {
            self.cordn_cmd(
                CordnCommand::CancelEvent {
                    room: asked.room,
                    coordinate: asked.coordinate,
                },
                cx,
            );
        }
        cx.notify();
    }
}

/// How many answered what, for a line under an event: `2 going · 1 maybe`.
/// Nothing when nobody has answered.
pub fn answer_counts(event: &CalendarEvent) -> String {
    let parts: Vec<String> = [
        (event.going.len(), "going"),
        (event.maybe.len(), "maybe"),
        (event.declined.len(), "can't go"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!("{count} {what}"))
    .collect();
    parts.join(" · ")
}

/// One day of a list of events: the events under it, each with what the
/// list keeps beside it.
pub type DayOf<T> = (NaiveDate, Vec<(Arc<CalendarEvent>, T)>);

/// One day of the Events tab: each event with the conversation row that
/// shows it.
pub type Day = DayOf<String>;

/// What the Events tab lists: the events of the open conversation that are
/// neither cancelled nor over, soonest first and by day.
pub fn upcoming(messages: &[Arc<ChatMessage>], now: u64) -> Vec<Day> {
    by_day(
        messages
            .iter()
            .filter_map(|message| Some((message.event.clone()?, message.item.clone()))),
        now,
    )
}

/// Events by day, soonest first, without those cancelled or over. One that
/// began on an earlier day and is still on is listed under today.
pub fn by_day<T>(
    listed: impl IntoIterator<Item = (Arc<CalendarEvent>, T)>,
    now: u64,
) -> Vec<DayOf<T>> {
    let today = clock::date(now);
    let mut events: Vec<(NaiveDate, Arc<CalendarEvent>, T)> = listed
        .into_iter()
        .filter(|(event, _)| !event.cancelled && !event.is_over(now))
        .map(|(event, with)| {
            let day = today.map_or(event.first_day, |today| event.first_day.max(today));
            (day, event, with)
        })
        .collect();
    // Within a day, all-day events come first, then by the hour.
    events.sort_by(|a, b| {
        (a.0, !a.1.all_day, a.1.start, &a.1.title).cmp(&(b.0, !b.1.all_day, b.1.start, &b.1.title))
    });
    let mut days: Vec<DayOf<T>> = Vec::new();
    for (day, event, with) in events {
        match days.last_mut() {
            Some((last, listed)) if *last == day => listed.push((event, with)),
            _ => days.push((day, vec![(event, with)])),
        }
    }
    days
}

/// What a day of the Events tab is headed with.
pub fn day_heading(day: NaiveDate, today: Option<NaiveDate>) -> String {
    match today.map(|today| (day - today).num_days()) {
        Some(0) => "Today".to_owned(),
        Some(1) => "Tomorrow".to_owned(),
        _ => format!("{}, {}", day.format("%A"), clock::date_text(day)),
    }
}

/// When an event is, said under the heading of `day`: its hours when it is
/// within that day, and the whole of it otherwise.
pub fn hours(event: &CalendarEvent, day: NaiveDate, now: u64, twelve_hour: bool) -> String {
    if event.first_day != day || event.last_day != day {
        return event.when(now, twelve_hour);
    }
    if event.all_day {
        return "All day".to_owned();
    }
    let start = clock::time_on(event.start, twelve_hour);
    match event.end {
        Some(end) => format!("{start} – {}", clock::time_on(end, twelve_hour)),
        None => start,
    }
}

fn detail(icon: Lucide, text: String, p: &HushroomPalette) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .gap_1p5()
        .child(
            div()
                .pt(px(2.0))
                .flex_shrink_0()
                .child(Icon::new(icon).size(px(12.0)).color(p.muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(p.secondary)
                .child(text),
        )
}

/// The card a conversation shows for the event of row `ix`. While the row
/// is still `sending`, the group does not have the event yet, and nothing
/// can be done with it.
pub fn card(
    store: &Entity<HushroomStore>,
    ix: usize,
    event: &Arc<CalendarEvent>,
    sending: bool,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let room = store
        .read(cx)
        .app
        .state
        .selected
        .clone()
        .unwrap_or_default();
    card_in(store, &room, &ix.to_string(), event, sending, p, cx)
}

/// An event's card for the event of `room`, wherever it is shown: `ix`
/// tells its buttons from those of the other cards on screen.
pub fn card_in(
    store: &Entity<HushroomStore>,
    room: &str,
    ix: &str,
    event: &Arc<CalendarEvent>,
    sending: bool,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let room = room.to_owned();
    let twelve_hour = store.read(cx).layout.twelve_hour_clock;
    let now = now();
    let mut when = event.when(now, twelve_hour);
    if event.edited {
        when.push_str(" · changed");
    }

    let link = event.link.clone().map(|link| {
        let st = store.clone();
        let shown = link.clone();
        div()
            .id(SharedString::from(format!("event-link-{ix}")))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                st.update(cx, |s, cx| s.handle_external_link(&link, cx));
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_1p5()
                    .child(
                        div().pt(px(2.0)).flex_shrink_0().child(
                            Icon::new(Lucide::ExternalLink)
                                .size(px(12.0))
                                .color(p.muted),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.accent)
                            .truncate()
                            .child(shown),
                    ),
            )
    });

    // Who answered what, one line for each answer somebody gave.
    let answered = Answer::ALL.into_iter().filter_map(|answer| {
        let names = event.answered(answer);
        (!names.is_empty()).then(|| {
            div()
                .w_full()
                .min_w_0()
                .text_size(px(11.0))
                .text_color(p.muted)
                .child(format!("{}: {}", answer.label(), names.join(", ")))
        })
    });

    let answers = (!event.cancelled).then(|| {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .children(Answer::ALL.into_iter().map(|answer| {
                let mine = event.mine == Some(answer);
                let count = event.answered(answer).len();
                let label = if count > 0 {
                    format!("{} · {count}", answer.label())
                } else {
                    answer.label().to_owned()
                };
                let st = store.clone();
                let (room, coordinate) = (room.clone(), event.coordinate.clone());
                Button::new(
                    SharedString::from(format!("event-answer-{ix}-{}", answer.label())),
                    label,
                )
                .size(ButtonSize::Xs)
                .variant(if mine {
                    ButtonVariant::Default
                } else {
                    ButtonVariant::Secondary
                })
                .disabled(sending)
                .on_click(move |_, _, cx| {
                    // An answer is changed for another, not taken back.
                    if mine {
                        return;
                    }
                    st.update(cx, |s, cx| {
                        s.cordn_cmd(
                            CordnCommand::AnswerEvent {
                                room: room.clone(),
                                coordinate: coordinate.clone(),
                                answer,
                            },
                            cx,
                        );
                    });
                })
            }))
    });

    let author = (event.own && !event.cancelled).then(|| {
        let st_edit = store.clone();
        let st_cancel = store.clone();
        let (edit_room, edit_event) = (room.clone(), event.clone());
        let asked = EventToCancel {
            room: room.clone(),
            coordinate: event.coordinate.clone(),
            title: event.title.clone(),
        };
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                Button::new(SharedString::from(format!("event-edit-{ix}")), "Edit")
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .icon(Lucide::Pencil)
                    .disabled(sending)
                    .on_click(move |_, _, cx| {
                        st_edit.update(cx, |s, cx| {
                            s.open_event_form(edit_room.clone(), Some(&edit_event), cx);
                        });
                    }),
            )
            .child(
                Button::new(
                    SharedString::from(format!("event-cancel-{ix}")),
                    "Cancel Event",
                )
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .disabled(sending)
                .on_click(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.event_to_cancel = Some(asked.clone());
                        cx.notify();
                    });
                }),
            )
    });

    let body = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .when(event.cancelled, |d| {
            d.child(
                div()
                    .flex()
                    .child(Badge::new("Cancelled").variant(BadgeVariant::Destructive)),
            )
        })
        .when(!event.location.is_empty(), |d| {
            d.child(detail(Lucide::MapPin, event.location.clone(), p))
        })
        .children(link)
        .when(!event.description.is_empty(), |d| {
            d.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.text)
                    .child(event.description.clone()),
            )
        })
        .children(answers)
        .children(answered);

    div()
        .mt_1()
        .max_w(px(420.0))
        .child(
            Card::compact()
                .title(event.title.clone())
                .description(when)
                .header_action(
                    Icon::new(Lucide::CalendarDays)
                        .size(px(14.0))
                        .color(if event.cancelled { p.muted } else { p.accent }),
                )
                .child(body)
                .when_some(author, |card, author| card.footer(author)),
        )
        .into_any_element()
}

/// The event form and the question before an event is cancelled, when
/// either is open.
pub fn dialogs(
    store: &Entity<HushroomStore>,
    s: &HushroomStore,
    p: &HushroomPalette,
) -> Vec<AnyElement> {
    let mut nodes = Vec::new();

    if let Some(open) = &s.event_form {
        let inputs = &s.event_inputs;
        let editing = open.original.is_some();
        let when = open.when;
        let all_day = when.all_day;
        let serial = open.serial;
        let twelve_hour = s.layout.twelve_hour_clock;
        let st_send = store.clone();
        let st_cancel = store.clone();
        let st_close = store.clone();
        let label = |text: &'static str| div().text_xs().text_color(p.muted).child(text);

        // A switch on a line of its own, with what it turns on to its left.
        let switch_row = |id: &'static str,
                          text: &'static str,
                          on: bool,
                          disabled: bool,
                          change: fn(&mut EventWhen, bool)| {
            let st = store.clone();
            div()
                .pt_1()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_xs().text_color(p.secondary).child(text))
                .child(
                    Switch::new(id)
                        .checked(on)
                        .disabled(disabled)
                        .on_checked_change(move |checked, _, cx| {
                            st.update(cx, |s, cx| {
                                s.change_event_time(|when| change(when, checked), cx);
                            });
                        }),
                )
        };
        // A day, chosen from a calendar.
        let day_picker =
            |name: &'static str, day: NaiveDate, change: fn(&mut EventWhen, NaiveDate)| {
                let st = store.clone();
                DatePicker::new(SharedString::from(format!("event-form-{name}-{serial}")))
                    .with_control_size(ControlSize::Sm)
                    .date(Some(simple_date(day)))
                    .selected_date(Some(clock::date_text(day)))
                    .on_select_date(move |picked, _, cx| {
                        if let Some(picked) = naive_date(picked) {
                            st.update(cx, |s, cx| {
                                s.change_event_time(|when| change(when, picked), cx);
                            });
                        }
                    })
            };
        // A time of day, chosen as an hour and a minute from two lists.
        let time_picker =
            |name: &'static str, time: NaiveTime, change: fn(&mut EventWhen, NaiveTime)| {
                let minutes = minute_choices(time.minute());
                let chosen_minute = minutes.iter().position(|minute| *minute == time.minute());
                let mut hour_list = Select::new(
                    SharedString::from(format!("event-form-{name}-hour-{serial}")),
                    "Hour",
                );
                for hour in 0..24 {
                    hour_list = hour_list.option(hour.to_string(), hour_label(hour, twelve_hour));
                }
                let mut minute_list = Select::new(
                    SharedString::from(format!("event-form-{name}-minute-{serial}")),
                    "Min",
                );
                for minute in &minutes {
                    minute_list = minute_list.option(minute.to_string(), format!("{minute:02}"));
                }
                let (st_hour, st_minute) = (store.clone(), store.clone());
                let hour_list = hour_list.with_control_size(ControlSize::Sm);
                let minute_list = minute_list.with_control_size(ControlSize::Sm);
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(HOUR_LIST_WIDTH)).flex_shrink_0().child(
                        hour_list.selected(Some(time.hour() as usize)).on_select(
                            move |hour, _, cx| {
                                let picked = NaiveTime::from_hms_opt(hour as u32, time.minute(), 0);
                                if let Some(picked) = picked {
                                    st_hour.update(cx, |s, cx| {
                                        s.change_event_time(|when| change(when, picked), cx);
                                    });
                                }
                            },
                        ),
                    ))
                    .child(
                        div().w(px(MINUTE_LIST_WIDTH)).flex_shrink_0().child(
                            minute_list
                                .selected(chosen_minute)
                                .on_select(move |index, _, cx| {
                                    let picked = minutes.get(index).and_then(|minute| {
                                        NaiveTime::from_hms_opt(time.hour(), *minute, 0)
                                    });
                                    if let Some(picked) = picked {
                                        st_minute.update(cx, |s, cx| {
                                            s.change_event_time(|when| change(when, picked), cx);
                                        });
                                    }
                                }),
                        ),
                    )
            };
        let line = |day: DatePicker, time: Option<gpui::Div>| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(day)
                .children(time)
        };

        let start = line(
            day_picker("start-day", when.start_date, |when, day| {
                when.set_start(day, when.start_time)
            }),
            (!all_day).then(|| {
                time_picker("start-time", when.start_time, |when, time| {
                    when.set_start(when.start_date, time)
                })
            }),
        );
        // The end: a moment for a timed event, a last day for an all-day one.
        let (end_switch, end) = if all_day {
            (
                switch_row(
                    "event-form-several-days",
                    "More than one day",
                    when.several_days,
                    false,
                    EventWhen::set_several_days,
                ),
                when.several_days.then(|| {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(label("Last day"))
                        .child(line(
                            day_picker("last-day", when.last_day, |when, day| when.last_day = day),
                            None,
                        ))
                }),
            )
        } else {
            (
                switch_row(
                    "event-form-ends",
                    "Ends",
                    when.ends,
                    false,
                    EventWhen::set_ends,
                ),
                when.ends.then(|| {
                    div().w_full().child(line(
                        day_picker("end-day", when.end_date, |when, day| when.end_date = day),
                        Some(time_picker("end-time", when.end_time, |when, time| {
                            when.end_time = time
                        })),
                    ))
                }),
            )
        };

        nodes.push(
            Dialog::new(
                "event-form-dialog",
                if editing { "Edit Event" } else { "New Event" },
            )
            .open(true)
            .confirm_label(if editing {
                "Save Changes"
            } else {
                "Post Event"
            })
            .on_confirm(move |_, _, cx| {
                st_send.update(cx, |s, cx| s.send_event_form(cx));
            })
            .on_cancel(move |_, _, cx| {
                st_cancel.update(cx, |s, cx| s.close_event_form(cx));
            })
            .on_open_change(move |open, _, cx| {
                if !open {
                    st_close.update(cx, |s, cx| s.close_event_form(cx));
                }
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(label("Title"))
                    .child(Input::new("event-form-title").state(&inputs.title))
                    .child(switch_row(
                        "event-form-all-day",
                        // The format keeps the two kinds of event apart, and
                        // one does not become the other.
                        if editing {
                            "All day (set when the event was posted)"
                        } else {
                            "All day"
                        },
                        all_day,
                        editing,
                        |when, on| when.all_day = on,
                    ))
                    .child(label(if all_day { "Day" } else { "Starts" }))
                    .child(start)
                    .child(end_switch)
                    .children(end)
                    .child(label("Location"))
                    .child(Input::new("event-form-location").state(&inputs.location))
                    .child(label("Link"))
                    .child(Input::new("event-form-link").state(&inputs.link))
                    .child(label("Description"))
                    .child(
                        Textarea::new("event-form-description")
                            .state(&inputs.description)
                            .rows(3)
                            .placeholder("Anything else people should know"),
                    )
                    .when(!all_day, |d| {
                        d.child(div().text_size(px(10.5)).text_color(p.faint).child(
                            "Times are by this device's clock. Each member sees them by their own.",
                        ))
                    })
                    .when_some(open.error.clone(), |d, error| {
                        d.child(div().text_xs().text_color(p.danger).child(error))
                    }),
            )
            .into_any_element(),
        );
    }

    if let Some(asked) = &s.event_to_cancel {
        let st_ok = store.clone();
        let st_keep = store.clone();
        nodes.push(
            AlertDialog::new("event-cancel-dialog", "Cancel This Event?")
                .open(true)
                .description(format!(
                    "“{}” is marked as cancelled for everyone in the group. It stays in the \
                     conversation with the answers people gave, and nobody can answer it any \
                     more.",
                    asked.title
                ))
                .confirm_label("Cancel Event")
                .cancel_label("Keep Event")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.cancel_asked_event(cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_keep.update(cx, |s, cx| {
                        s.event_to_cancel = None;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }

    nodes
}

/// The heading of a day in a list of what is coming up.
pub fn day_title(day: NaiveDate, today: Option<NaiveDate>, p: &HushroomPalette) -> AnyElement {
    div()
        .w_full()
        .pt_2()
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(p.muted)
        .child(day_heading(day, today).to_uppercase())
        .into_any_element()
}

/// An event's row in a list of what is coming up, under the heading of
/// `day`: its title and this account's answer, its hours, the group it is
/// in when the list is of more than one, where it is and who answered.
/// What choosing it does is the list's to say.
pub fn row(
    id: SharedString,
    event: &CalendarEvent,
    day: NaiveDate,
    group: Option<&str>,
    now: u64,
    twelve_hour: bool,
    p: &HushroomPalette,
) -> gpui::Stateful<gpui::Div> {
    let counts = answer_counts(event);
    let hover = p.row_hover;
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .p_2()
        .rounded(p.scaled_radius(rems(0.375)))
        .bg(p.sunken)
        .border_1()
        .border_color(p.line)
        .hover(move |d| d.bg(hover))
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(event.title.clone()),
                )
                .when_some(event.mine, |d, mine| {
                    d.child(Badge::new(mine.label()).variant(match mine {
                        Answer::Going => BadgeVariant::Success,
                        Answer::Maybe => BadgeVariant::Outline,
                        Answer::CantGo => BadgeVariant::Secondary,
                    }))
                }),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.secondary)
                .child(hours(event, day, now, twelve_hour)),
        )
        .when_some(group, |d, group| {
            d.child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent)
                    .truncate()
                    .child(group.to_owned()),
            )
        })
        .when(!event.location.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.muted)
                    .truncate()
                    .child(event.location.clone()),
            )
        })
        .when(!counts.is_empty(), |d| {
            d.child(div().text_size(px(11.0)).text_color(p.muted).child(counts))
        })
}

/// The Events tab's page: what is coming up in the open conversation, by
/// day. Choosing an event goes to its card in the conversation.
pub fn render_tab(
    store: &Entity<HushroomStore>,
    room_id: &str,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let (messages, twelve_hour, can_write) = {
        let s = store.read(cx);
        (
            s.app.state.messages.clone(),
            s.layout.twelve_hour_clock,
            s.app.can_create_polls(),
        )
    };
    let now = now();
    let today = clock::date(now);
    let days = upcoming(&messages, now);

    let st_new = store.clone();
    let new_room = room_id.to_owned();
    let new_event = can_write.then(|| {
        Button::new("events-tab-new", "New Event")
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Secondary)
            .icon(Lucide::Plus)
            .on_click(move |_, _, cx| {
                st_new.update(cx, |s, cx| s.open_event_form(new_room.clone(), None, cx));
            })
    });

    let mut rows: Vec<AnyElement> = Vec::new();
    let mut ix = 0usize;
    for (day, listed) in &days {
        rows.push(day_title(*day, today, p));
        for (event, item) in listed {
            let st = store.clone();
            let item = item.clone();
            rows.push(
                row(
                    SharedString::from(format!("events-tab-row-{ix}")),
                    event,
                    *day,
                    None,
                    now,
                    twelve_hour,
                    p,
                )
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    st.update(cx, |s, cx| s.dispatch(Action::Jump(item.clone()), cx));
                })
                .into_any_element(),
            );
            ix += 1;
        }
    }

    div()
        .id("group-events")
        .w_full()
        .px_3()
        .pt_3()
        .pb_3()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.muted)
                        .child("UPCOMING"),
                )
                .children(new_event),
        )
        .when(days.is_empty(), |d| {
            d.child(div().text_xs().text_color(p.muted).child(
                "Nothing is coming up in this group. An event is posted from the + menu beside the message box.",
            ))
        })
        .children(rows)
        .child(div().pt_2().text_size(px(10.0)).text_color(p.faint).child(
            "Events that are over or cancelled stay in the conversation.",
        ))
        .into_any_element()
}

/// How many events the Events tab lists, for its mark.
pub fn upcoming_count(messages: &[Arc<ChatMessage>], now: u64) -> usize {
    upcoming(messages, now)
        .iter()
        .map(|(_, listed)| listed.len())
        .sum()
}

/// The time the tab and the cards count from.
pub fn now_seconds() -> u64 {
    now()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn row(item: &str, event: CalendarEvent) -> Arc<ChatMessage> {
        Arc::new(ChatMessage {
            item: item.to_owned(),
            event: Some(Arc::new(event)),
            ..Default::default()
        })
    }

    fn timed(title: &str, start: u64, end: Option<u64>) -> CalendarEvent {
        let (first_day, last_day) = CalendarEvent::local_days(start, end);
        CalendarEvent {
            title: title.to_owned(),
            start,
            end,
            first_day,
            last_day,
            ..Default::default()
        }
    }

    fn all_day(title: &str, first: NaiveDate, last: NaiveDate) -> CalendarEvent {
        CalendarEvent {
            title: title.to_owned(),
            all_day: true,
            first_day: first,
            last_day: last,
            ..Default::default()
        }
    }

    /// Noon today on this device, so that a few hours either way stay
    /// within the day wherever the test runs.
    fn noon() -> u64 {
        use chrono::{Local, TimeZone};
        let today = Local::now().date_naive();
        let at = Local
            .from_local_datetime(&today.and_hms_opt(12, 0, 0).unwrap())
            .earliest()
            .unwrap();
        at.timestamp() as u64
    }

    #[test]
    fn the_tab_lists_what_is_coming_up_by_day_and_soonest_first() {
        let now = noon();
        let today = clock::date(now).unwrap();
        let tomorrow = today.succ_opt().unwrap();
        let mut cancelled = timed("Cancelled", now + 3_600, None);
        cancelled.cancelled = true;
        let messages = vec![
            row(
                "later",
                timed("Later today", now + 7_200, Some(now + 9_000)),
            ),
            row("over", timed("Over", now - 7_200, Some(now - 3_600))),
            row("cancelled", cancelled),
            row("sooner", timed("Sooner today", now + 3_600, None)),
            row("holiday", all_day("Holiday", today, today)),
            row("next", all_day("Tomorrow's", tomorrow, tomorrow)),
            // Began yesterday and runs through tomorrow: it is on today.
            row("trip", all_day("Trip", today.pred_opt().unwrap(), tomorrow)),
            row(
                "past",
                all_day("Past", today.pred_opt().unwrap(), today.pred_opt().unwrap()),
            ),
            // A plain message is no event.
            Arc::new(ChatMessage::default()),
        ];
        let days = upcoming(&messages, now);
        let items: Vec<(NaiveDate, Vec<&str>)> = days
            .iter()
            .map(|(day, listed)| (*day, listed.iter().map(|(_, item)| item.as_str()).collect()))
            .collect();
        assert_eq!(
            items,
            vec![
                (today, vec!["holiday", "trip", "sooner", "later"]),
                (tomorrow, vec!["next"]),
            ]
        );
        assert_eq!(upcoming_count(&messages, now), 5);
        assert_eq!(day_heading(today, Some(today)), "Today");
        assert_eq!(day_heading(tomorrow, Some(today)), "Tomorrow");
        let further = today + chrono::Days::new(9);
        assert!(day_heading(further, Some(today)).ends_with(&clock::date_text(further)));
    }

    #[test]
    fn an_event_says_its_hours_under_its_day_and_the_whole_of_it_otherwise() {
        let now = noon();
        let today = clock::date(now).unwrap();
        let party = timed("Party", now + 3_600, Some(now + 7_200));
        let said = hours(&party, today, now, false);
        assert_eq!(
            said,
            format!(
                "{} – {}",
                clock::time_on(now + 3_600, false),
                clock::time_on(now + 7_200, false)
            )
        );
        assert_eq!(
            hours(&timed("Moment", now + 3_600, None), today, now, false),
            clock::time_on(now + 3_600, false)
        );
        assert_eq!(
            hours(&all_day("Holiday", today, today), today, now, false),
            "All day"
        );
        // One that runs over several days names them.
        let trip = all_day("Trip", today, today + chrono::Days::new(2));
        assert_eq!(hours(&trip, today, now, false), trip.when(now, false));
        let long = timed("Long", now + 3_600, Some(now + 2 * DAY));
        assert_eq!(hours(&long, today, now, false), long.when(now, false));
    }

    fn at(day: &str, time: &str) -> NaiveDateTime {
        parse_date(day).unwrap().and_time(parse_time(time).unwrap())
    }

    fn fields(when: &EventWhen) -> [String; 4] {
        let (start_date, start_time, end_date, end_time) = when.fields();
        [start_date, start_time, end_date, end_time]
    }

    #[test]
    fn a_new_event_starts_at_the_next_hour_and_lasts_one() {
        let when = EventWhen::starting(at("2026-12-07", "19:12"));
        assert!(when.ends && !when.all_day && !when.several_days);
        assert_eq!(fields(&when), ["2026-12-07", "20:00", "", "21:00"]);
        // Late in the evening it is tomorrow's.
        let late = EventWhen::starting(at("2026-12-31", "23:30"));
        assert_eq!(fields(&late), ["2027-01-01", "00:00", "", "01:00"]);
        // Without an end it is a moment.
        let mut moment = when;
        moment.set_ends(false);
        assert_eq!(fields(&moment), ["2026-12-07", "20:00", "", ""]);
        // As a whole day it is that day, or through the next when it is more.
        let mut day = when;
        day.all_day = true;
        assert_eq!(fields(&day), ["2026-12-07", "", "", ""]);
        day.set_several_days(true);
        assert_eq!(fields(&day), ["2026-12-07", "", "2026-12-08", ""]);
    }

    #[test]
    fn moving_the_start_moves_the_end_with_it() {
        let mut when = EventWhen::starting(at("2026-12-07", "19:12"));
        when.set_start(when.start_date, parse_time("23:30").unwrap());
        // An end past midnight names its day.
        assert_eq!(
            fields(&when),
            ["2026-12-07", "23:30", "2026-12-08", "00:30"]
        );
        when.set_start(parse_date("2026-12-24").unwrap(), when.start_time);
        assert_eq!(
            fields(&when),
            ["2026-12-24", "23:30", "2026-12-25", "00:30"]
        );
        // The last day of an all-day event moves as well.
        when.all_day = true;
        when.set_several_days(true);
        when.last_day = parse_date("2026-12-27").unwrap();
        when.set_start(parse_date("2026-12-20").unwrap(), when.start_time);
        assert_eq!(fields(&when), ["2026-12-20", "", "2026-12-23", ""]);
        // An end that is not after the start is put an hour after it when
        // it is switched on.
        let mut when = EventWhen::starting(at("2026-12-07", "19:12"));
        when.set_ends(false);
        when.end_time = parse_time("08:00").unwrap();
        when.set_ends(true);
        assert_eq!(fields(&when), ["2026-12-07", "20:00", "", "21:00"]);
    }

    #[test]
    fn an_event_that_exists_fills_the_pickers_and_reads_back_as_it_was() {
        let now = at("2026-12-07", "19:12");
        for (all_day, was) in [
            (false, ["2031-05-06", "18:30", "", "20:00"]),
            (false, ["2031-05-06", "23:00", "2031-05-07", "01:00"]),
            (false, ["2031-05-06", "18:32", "", ""]),
            (true, ["2031-05-06", "", "", ""]),
            (true, ["2031-05-06", "", "2031-05-08", ""]),
        ] {
            let form = EventForm {
                all_day,
                start_date: was[0].into(),
                start_time: was[1].into(),
                end_date: was[2].into(),
                end_time: was[3].into(),
                ..Default::default()
            };
            let when = EventWhen::of(&form, now);
            assert_eq!(fields(&when), was, "{was:?}");
            assert_eq!(when.ends, !was[3].is_empty());
            assert_eq!(when.several_days, all_day && !was[2].is_empty());
        }
    }

    #[test]
    fn the_time_lists_offer_every_fifth_minute_and_the_one_in_use() {
        assert_eq!(minute_choices(30).len(), 12);
        let odd = minute_choices(32);
        assert_eq!(odd.len(), 13);
        assert_eq!(odd[6..9], [30, 32, 35]);
        assert_eq!(hour_label(0, false), "00");
        assert_eq!(hour_label(18, false), "18");
        assert_eq!(hour_label(0, true), "12 AM");
        assert_eq!(hour_label(12, true), "12 PM");
        assert_eq!(hour_label(18, true), "6 PM");
    }

    #[test]
    fn answers_are_counted_only_where_somebody_gave_one() {
        let mut event = timed("Party", 1_800_000_000, None);
        assert_eq!(answer_counts(&event), "");
        event.going = vec!["You".into(), "Ada".into()];
        event.declined = vec!["Bo".into()];
        assert_eq!(answer_counts(&event), "2 going · 1 can't go");
    }
}
