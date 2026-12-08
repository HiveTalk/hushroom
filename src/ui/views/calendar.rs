//! Calendar events on screen: the card a conversation shows for one, the
//! form one is written in, the question asked before one is cancelled, and
//! the Events tab of the members pane.
//!
//! The form's state is kept here and in the store, not in the application:
//! what it sends is one command, and nothing else needs to know it is open.

use std::sync::Arc;

use chrono::NaiveDate;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, div, prelude::*, px,
};
use hushroom_core::{
    application::Action,
    calendar_event::{Answer, CalendarEvent, EventForm},
    chat::{self, ChatMessage, CordnCommand},
    clock,
};
use kit::icons::{Icon, Lucide};
use kit::text::{Input, InputState};
use kit::ui::{
    AlertDialog, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, Dialog, Switch,
};

use crate::ui::{store::HushroomStore, theme::HushroomPalette};

/// The event form's text fields. They live as long as the window does and
/// are filled each time the form opens.
pub struct EventInputs {
    pub title: Entity<InputState>,
    pub start_date: Entity<InputState>,
    pub start_time: Entity<InputState>,
    pub end_date: Entity<InputState>,
    pub end_time: Entity<InputState>,
    pub location: Entity<InputState>,
    pub link: Entity<InputState>,
    pub description: Entity<InputState>,
}

const DATE_HINT: &str = "YYYY-MM-DD";
const TIME_HINT: &str = "18:30 or 6:30 pm";

impl EventInputs {
    pub fn new(cx: &mut App) -> Self {
        let mut input = |placeholder: &'static str, multiline: bool| {
            cx.new(|cx| {
                let mut state = InputState::new(cx);
                state.placeholder = placeholder.into();
                if multiline {
                    state.multiline = true;
                    state.min_rows = 2;
                }
                state
            })
        };
        Self {
            title: input("What is happening", false),
            start_date: input(DATE_HINT, false),
            start_time: input(TIME_HINT, false),
            end_date: input(DATE_HINT, false),
            end_time: input(TIME_HINT, false),
            location: input("Where", false),
            link: input("https://…", false),
            description: input("Anything else people should know", true),
        }
    }

    fn fill(&self, form: &EventForm, cx: &mut App) {
        for (input, text) in [
            (&self.title, &form.title),
            (&self.start_date, &form.start_date),
            (&self.start_time, &form.start_time),
            (&self.end_date, &form.end_date),
            (&self.end_time, &form.end_time),
            (&self.location, &form.location),
            (&self.link, &form.link),
            (&self.description, &form.description),
        ] {
            input.update(cx, |state, cx| state.set_content(text.clone(), cx));
        }
    }

    fn read(&self, all_day: bool, cx: &App) -> EventForm {
        let text = |input: &Entity<InputState>| input.read(cx).content.to_string();
        EventForm {
            title: text(&self.title),
            all_day,
            start_date: text(&self.start_date),
            start_time: text(&self.start_time),
            end_date: text(&self.end_date),
            end_time: text(&self.end_time),
            location: text(&self.location),
            link: text(&self.link),
            description: text(&self.description),
        }
    }
}

/// The event form while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenEventForm {
    pub room: String,
    /// The event being changed, or none for a new one.
    pub original: Option<Arc<CalendarEvent>>,
    pub all_day: bool,
    /// What was wrong with the form when it was last sent.
    pub error: Option<String>,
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
    /// Opens the form in `room`: empty and starting today for a new event,
    /// or holding `event` to change it.
    pub fn open_event_form(
        &mut self,
        room: String,
        event: Option<&Arc<CalendarEvent>>,
        cx: &mut Context<Self>,
    ) {
        let form = match event {
            Some(event) => EventForm::of(event),
            None => EventForm {
                start_date: clock::date(now())
                    .map(|today| today.format("%Y-%m-%d").to_string())
                    .unwrap_or_default(),
                ..Default::default()
            },
        };
        self.event_inputs.fill(&form, cx);
        self.composer_plus_open = false;
        self.event_form = Some(OpenEventForm {
            room,
            original: event.cloned(),
            all_day: form.all_day,
            error: None,
        });
        cx.notify();
    }

    pub fn close_event_form(&mut self, cx: &mut Context<Self>) {
        if self.event_form.take().is_some() {
            cx.notify();
        }
    }

    /// Posts what the form holds, or says in the form what is wrong with it
    /// and leaves it open.
    pub fn send_event_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.event_form.clone() else {
            return;
        };
        let form = self.event_inputs.read(open.all_day, cx);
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

/// One day of the Events tab: the events listed under it, each with the
/// conversation row that shows it.
pub type Day = (NaiveDate, Vec<(Arc<CalendarEvent>, String)>);

/// What the Events tab lists: the events of the open conversation that are
/// neither cancelled nor over, soonest first and by day. One that began on
/// an earlier day and is still on is listed under today.
pub fn upcoming(messages: &[Arc<ChatMessage>], now: u64) -> Vec<Day> {
    let today = clock::date(now);
    let mut events: Vec<(NaiveDate, Arc<CalendarEvent>, String)> = messages
        .iter()
        .filter_map(|message| Some((message.event.clone()?, message.item.clone())))
        .filter(|(event, _)| !event.cancelled && !event.is_over(now))
        .map(|(event, item)| {
            let day = today.map_or(event.first_day, |today| event.first_day.max(today));
            (day, event, item)
        })
        .collect();
    // Within a day, all-day events come first, then by the hour.
    events.sort_by(|a, b| {
        (a.0, !a.1.all_day, a.1.start, &a.1.title).cmp(&(b.0, !b.1.all_day, b.1.start, &b.1.title))
    });
    let mut days: Vec<Day> = Vec::new();
    for (day, event, item) in events {
        match days.last_mut() {
            Some((last, listed)) if *last == day => listed.push((event, item)),
            _ => days.push((day, vec![(event, item)])),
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
    let (room, twelve_hour) = {
        let s = store.read(cx);
        (
            s.app.state.selected.clone().unwrap_or_default(),
            s.layout.twelve_hour_clock,
        )
    };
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
        let all_day = open.all_day;
        let st_send = store.clone();
        let st_cancel = store.clone();
        let st_close = store.clone();
        let st_all_day = store.clone();
        let label = |text: &'static str| div().text_xs().text_color(p.muted).child(text);
        let pair = |date: AnyElement, time: Option<AnyElement>| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(date))
                .when_some(time, |d, time| {
                    d.child(div().w(px(170.0)).flex_shrink_0().child(time))
                })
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
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_xs().text_color(p.secondary).child(if editing {
                                // The format keeps the two kinds of event
                                // apart, and one does not become the other.
                                "All day (set when the event was posted)"
                            } else {
                                "All day"
                            }))
                            .child(
                                Switch::new("event-form-all-day")
                                    .checked(all_day)
                                    .disabled(editing)
                                    .on_checked_change(move |checked, _, cx| {
                                        st_all_day.update(cx, |s, cx| {
                                            if let Some(open) = &mut s.event_form {
                                                open.all_day = checked;
                                                open.error = None;
                                            }
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .child(label(if all_day { "First day" } else { "Starts" }))
                    .child(pair(
                        Input::new("event-form-start-date")
                            .state(&inputs.start_date)
                            .into_any_element(),
                        (!all_day).then(|| {
                            Input::new("event-form-start-time")
                                .state(&inputs.start_time)
                                .into_any_element()
                        }),
                    ))
                    .child(label(if all_day {
                        "Last day, if it is more than one"
                    } else {
                        "Ends, if you want to say: a time, and a date when it is another day"
                    }))
                    .child(pair(
                        Input::new("event-form-end-date")
                            .state(&inputs.end_date)
                            .into_any_element(),
                        (!all_day).then(|| {
                            Input::new("event-form-end-time")
                                .state(&inputs.end_time)
                                .into_any_element()
                        }),
                    ))
                    .child(label("Location"))
                    .child(Input::new("event-form-location").state(&inputs.location))
                    .child(label("Link"))
                    .child(Input::new("event-form-link").state(&inputs.link))
                    .child(label("Description"))
                    .child(Input::new("event-form-description").state(&inputs.description))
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
        rows.push(
            div()
                .w_full()
                .pt_2()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.muted)
                .child(day_heading(*day, today).to_uppercase())
                .into_any_element(),
        );
        for (event, item) in listed {
            let st = store.clone();
            let item = item.clone();
            let counts = answer_counts(event);
            let hover = p.row_hover;
            rows.push(
                div()
                    .id(SharedString::from(format!("events-tab-row-{ix}")))
                    .w_full()
                    .min_w_0()
                    .p_2()
                    .rounded_md()
                    .bg(p.sunken)
                    .border_1()
                    .border_color(p.line)
                    .hover(move |d| d.bg(hover))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        st.update(cx, |s, cx| s.dispatch(Action::Jump(item.clone()), cx));
                    })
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
                    .child(div().text_xs().text_color(p.secondary).child(hours(
                        event,
                        *day,
                        now,
                        twelve_hour,
                    )))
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

    #[test]
    fn answers_are_counted_only_where_somebody_gave_one() {
        let mut event = timed("Party", 1_800_000_000, None);
        assert_eq!(answer_counts(&event), "");
        event.going = vec!["You".into(), "Ada".into()];
        event.declined = vec!["Bo".into()];
        assert_eq!(answer_counts(&event), "2 going · 1 can't go");
    }
}
