//! The Events page, opened from the window bar: a calendar of every
//! group's events, past and to come, by month, week or day. The Events tab
//! of the members pane (`calendar.rs`) lists what is coming up in one
//! group, from the conversation on screen; this shows them all, from what
//! the backend reads of each group's events.
//!
//! It is laid out as the web client's group calendar is
//! (`GroupCalendar.svelte` in `Cordn-msg/cordn-web`): a month is a grid of
//! days with a dot for each event, up to three, above the events of the day
//! chosen; a week and a day are lists. Choosing an event opens its card in
//! place. Unlike the web client's it is of every group, with a list to
//! narrow it to one, and each of its three ranges can be stepped through.
//!
//! It takes the place of the conversation and is reached from the window
//! bar, not from the side navigation, so that it is where it is however the
//! conversations beside it are laid out.

use std::{collections::BTreeMap, sync::Arc};

use chrono::{Datelike, Days, Months, NaiveDate};
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px, rems,
};
use hushroom_core::{
    application::Action,
    calendar_event::{CalendarEvent, Listed},
    chat::ChatRoom,
    clock,
};
use kit::icons::Lucide;
use kit::primitives::{ControlSize, Side, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{Button, ButtonSize, ButtonVariant, Select};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        calendar,
        common::{SegmentedTab, icon_btn, segmented_tabs},
    },
};

/// How much of the calendar the page shows at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Span {
    #[default]
    Month,
    Week,
    Day,
}

impl Span {
    pub const ALL: [Self; 3] = [Self::Month, Self::Week, Self::Day];

    pub fn label(self) -> &'static str {
        match self {
            Self::Month => "Month",
            Self::Week => "Week",
            Self::Day => "Day",
        }
    }
}

/// The Events page while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventsPage {
    pub span: Span,
    /// The day chosen: the one whose events a month lists under its grid,
    /// a day of the week shown, or the day shown.
    pub chosen: NaiveDate,
    /// The month the grid shows, by its first day. Stepping through months
    /// leaves the chosen day where it is.
    pub month: NaiveDate,
    /// The group whose events are shown, by its room; every group's when
    /// none.
    pub group: Option<String>,
    /// The event whose card is open, by its room and its address there.
    pub open: Option<(String, String)>,
    /// `AppState::selection_version` when the page was opened. A
    /// conversation chosen since then shows in the page's place.
    pub selection: u64,
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// The week `day` is in, from its Sunday, as the kit's calendar in the
/// event form counts weeks.
pub fn week_of(day: NaiveDate) -> [NaiveDate; 7] {
    let back = u64::from(day.weekday().num_days_from_sunday());
    let first = day.checked_sub_days(Days::new(back)).unwrap_or(day);
    std::array::from_fn(|ix| {
        first
            .checked_add_days(Days::new(ix as u64))
            .unwrap_or(first)
    })
}

/// The weeks a month's grid shows: every week that has a day of the month
/// whose first day is `month`.
pub fn month_weeks(month: NaiveDate) -> Vec<[NaiveDate; 7]> {
    let mut weeks = vec![week_of(month)];
    while let Some(next) = weeks
        .last()
        .and_then(|week| week[6].succ_opt())
        .filter(|next| (next.year(), next.month()) == (month.year(), month.month()))
    {
        weeks.push(week_of(next));
    }
    weeks
}

impl EventsPage {
    pub fn at(today: NaiveDate, selection: u64) -> Self {
        Self {
            span: Span::Month,
            chosen: today,
            month: first_of_month(today),
            group: None,
            open: None,
            selection,
        }
    }

    /// Chooses a day. The month shown is the one it is in.
    pub fn choose(&mut self, day: NaiveDate) {
        self.chosen = day;
        self.month = first_of_month(day);
    }

    /// Steps back or on by what the page shows: a month, which leaves the
    /// chosen day, or a week or a day, which moves it.
    pub fn step(&mut self, on: bool) {
        let moved = match (self.span, on) {
            (Span::Month, true) => self.month.checked_add_months(Months::new(1)),
            (Span::Month, false) => self.month.checked_sub_months(Months::new(1)),
            (Span::Week, true) => self.chosen.checked_add_days(Days::new(7)),
            (Span::Week, false) => self.chosen.checked_sub_days(Days::new(7)),
            (Span::Day, true) => self.chosen.succ_opt(),
            (Span::Day, false) => self.chosen.pred_opt(),
        };
        match (self.span, moved) {
            (Span::Month, Some(month)) => self.month = month,
            (_, Some(day)) => self.choose(day),
            (_, None) => {}
        }
    }

    /// What the page shows already has today in it, chosen where a day is:
    /// going to today would change nothing.
    pub fn at_today(&self, today: NaiveDate) -> bool {
        match self.span {
            Span::Month => self.chosen == today && self.month == first_of_month(today),
            Span::Week => week_of(self.chosen).contains(&today),
            Span::Day => self.chosen == today,
        }
    }

    /// The days whose events are listed: the chosen day, or its week.
    pub fn days(&self) -> Vec<NaiveDate> {
        match self.span {
            Span::Month | Span::Day => vec![self.chosen],
            Span::Week => week_of(self.chosen).to_vec(),
        }
    }

    /// What is shown, in words: `December 2026`, a week by its first and
    /// last day, or a day.
    pub fn title(&self) -> String {
        match self.span {
            Span::Month => self.month.format("%B %Y").to_string(),
            Span::Week => {
                let week = week_of(self.chosen);
                format!(
                    "{} – {}",
                    clock::date_text(week[0]),
                    clock::date_text(week[6])
                )
            }
            Span::Day => day_name(self.chosen),
        }
    }
}

fn day_name(day: NaiveDate) -> String {
    format!("{}, {}", day.format("%A"), clock::date_text(day))
}

/// Where an event of the page is: the room of its group, what the group is
/// called there, and the row of the conversation that shows the event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub room: String,
    pub group: String,
    pub item: String,
}

/// A day's events, all-day ones first and then by the hour.
pub type OnDay = Vec<(Arc<CalendarEvent>, Place)>;

fn group_name(room: &ChatRoom) -> String {
    let mark = if room.direct { '@' } else { '#' };
    format!("{mark}{}", room.name)
}

/// The groups that have events, each with its room when it is listed. A
/// group that is no longer listed, as after leaving it, is left out.
fn listed_rooms<'a>(
    calendars: &'a BTreeMap<String, Vec<Listed>>,
    rooms: &'a [Arc<ChatRoom>],
) -> impl Iterator<Item = (&'a ChatRoom, &'a Vec<Listed>)> {
    calendars.iter().filter_map(|(id, listed)| {
        let room = rooms.iter().find(|room| room.id == *id)?;
        Some((&**room, listed))
    })
}

/// The events of each day from `first` through `last`, under every day
/// they cover: those of `group`, or of every listed group when none. Days
/// with none are not in it. An event is counted for the days asked for and
/// no others, however long it says it lasts.
pub fn events_in(
    calendars: &BTreeMap<String, Vec<Listed>>,
    rooms: &[Arc<ChatRoom>],
    group: Option<&str>,
    first: NaiveDate,
    last: NaiveDate,
) -> BTreeMap<NaiveDate, OnDay> {
    let mut days: BTreeMap<NaiveDate, OnDay> = BTreeMap::new();
    for (room, listed) in listed_rooms(calendars, rooms) {
        if group.is_some_and(|group| group != room.id) {
            continue;
        }
        let name = group_name(room);
        for listed in listed.iter().filter(|listed| !listed.event.cancelled) {
            let mut day = listed.event.first_day.max(first);
            while day <= listed.event.last_day.min(last) {
                days.entry(day).or_default().push((
                    listed.event.clone(),
                    Place {
                        room: room.id.clone(),
                        group: name.clone(),
                        item: listed.item.clone(),
                    },
                ));
                let Some(next) = day.succ_opt() else { break };
                day = next;
            }
        }
    }
    for on_day in days.values_mut() {
        on_day.sort_by(|a, b| {
            (!a.0.all_day, a.0.start, &a.0.title).cmp(&(!b.0.all_day, b.0.start, &b.0.title))
        });
    }
    days
}

/// How many events are coming up in every listed group, for the mark on
/// the page's button. The window bar asks each time it is drawn.
pub fn count(
    calendars: &BTreeMap<String, Vec<Listed>>,
    rooms: &[Arc<ChatRoom>],
    now: u64,
) -> usize {
    listed_rooms(calendars, rooms)
        .flat_map(|(_, listed)| listed)
        .filter(|listed| !listed.event.cancelled && !listed.event.is_over(now))
        .count()
}

impl HushroomStore {
    /// The Events page is in the conversation's place: it was opened, and
    /// no conversation has been chosen since.
    pub fn events_page_showing(&self) -> bool {
        self.events_page
            .as_ref()
            .is_some_and(|page| page.selection == self.app.state.selection_version)
    }

    /// Opens the Events page at this month and today, or closes it.
    pub fn toggle_events_page(&mut self, cx: &mut Context<Self>) {
        if self.events_page_showing() {
            self.events_page = None;
        } else {
            let today = clock::date(calendar::now_seconds()).unwrap_or_default();
            self.events_page = Some(EventsPage::at(today, self.app.state.selection_version));
            self.inbox_open = false;
            self.events_page_scroll
                .update(cx, |scroll, _| scroll.set_scroll_y_synced(0.0));
        }
        cx.notify();
    }

    pub fn close_events_page(&mut self, cx: &mut Context<Self>) {
        if self.events_page.take().is_some() {
            cx.notify();
        }
    }

    fn change_events_page(&mut self, change: impl FnOnce(&mut EventsPage), cx: &mut Context<Self>) {
        if let Some(page) = &mut self.events_page {
            change(page);
        }
        cx.notify();
    }
}

/// The page, when it is showing.
pub fn render(
    store: &Entity<HushroomStore>,
    _window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let p = cx.global::<HushroomPalette>().clone();
    let now = calendar::now_seconds();
    let (page, scroll, calendars, rooms, twelve_hour, new_event_in) = {
        let s = store.read(cx);
        if !s.events_page_showing() {
            return None;
        }
        let page = s.events_page.clone()?;
        let state = &s.app.state;
        // A new event goes to the group the page is narrowed to, or else
        // to the conversation the page was opened over.
        let new_event_in = page
            .group
            .clone()
            .or_else(|| state.selected.clone())
            .filter(|room| !state.preview && state.can_write_in(room))
            .and_then(|id| {
                let room = state.rooms.iter().find(|room| room.id == id)?;
                Some((id, group_name(room)))
            });
        (
            page,
            s.events_page_scroll.clone(),
            state.calendars.clone(),
            state.rooms.clone(),
            s.layout.twelve_hour_clock,
            new_event_in,
        )
    };
    let today = clock::date(now).unwrap_or(page.chosen);

    // The bar: the three ranges, the steps through them, and what narrows
    // and adds.
    let st_span = store.clone();
    let spans = segmented_tabs(
        "events-page-span",
        Span::ALL
            .into_iter()
            .map(|span| {
                SegmentedTab::new(
                    SharedString::from(format!("events-page-span-{}", span.label())),
                    span.label(),
                    span == page.span,
                )
            })
            .collect(),
        &p,
        move |ix, _, cx| {
            st_span.update(cx, |s, cx| {
                s.change_events_page(
                    |page| page.span = Span::ALL.get(ix).copied().unwrap_or_default(),
                    cx,
                );
            });
        },
    );
    let (st_back, st_on) = (store.clone(), store.clone());
    let steps = div()
        .flex()
        .items_center()
        .gap_0p5()
        .child(icon_btn(
            "events-page-back",
            Lucide::ChevronLeft,
            format!("Previous {}", page.span.label().to_lowercase()),
            false,
            Side::Bottom,
            &p,
            move |_, cx| {
                st_back.update(cx, |s, cx| {
                    s.change_events_page(|page| page.step(false), cx)
                })
            },
        ))
        .child(icon_btn(
            "events-page-on",
            Lucide::ChevronRight,
            format!("Next {}", page.span.label().to_lowercase()),
            false,
            Side::Bottom,
            &p,
            move |_, cx| st_on.update(cx, |s, cx| s.change_events_page(|page| page.step(true), cx)),
        ));

    // The groups the page can be narrowed to: those that have events.
    let with_events: Vec<(String, String)> = listed_rooms(&calendars, &rooms)
        .map(|(room, _)| (room.id.clone(), group_name(room)))
        .collect();
    let mut groups = Select::new("events-page-group", "All groups").option("", "All groups");
    for (id, name) in &with_events {
        groups = groups.option(id.clone(), name.clone());
    }
    let chosen_group = page
        .group
        .as_ref()
        .and_then(|group| with_events.iter().position(|(id, _)| id == group))
        .map_or(0, |ix| ix + 1);
    let st_group = store.clone();
    let group_ids: Vec<String> = with_events.iter().map(|(id, _)| id.clone()).collect();
    let groups = groups
        .with_control_size(ControlSize::Sm)
        .selected(Some(chosen_group))
        .on_select(move |ix, _, cx| {
            let group = ix.checked_sub(1).and_then(|ix| group_ids.get(ix).cloned());
            st_group.update(cx, |s, cx| {
                s.change_events_page(
                    |page| {
                        page.group = group;
                        page.open = None;
                    },
                    cx,
                );
            });
        });

    let st_today = store.clone();
    let to_today = (!page.at_today(today)).then(|| {
        Button::new("events-page-today", "Today")
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, _, cx| {
                st_today.update(cx, |s, cx| {
                    s.change_events_page(|page| page.choose(today), cx)
                });
            })
    });
    let new_event = new_event_in.map(|(room, name)| {
        let st = store.clone();
        let day = page.chosen;
        Button::new(
            "events-page-new",
            format!("New Event in {}", shortened(&name)),
        )
        .size(ButtonSize::Xs)
        .variant(ButtonVariant::Secondary)
        .icon(Lucide::Plus)
        .on_click(move |_, _, cx| {
            st.update(cx, |s, cx| s.open_event_form_on(room.clone(), day, cx));
        })
    });
    let st_close = store.clone();
    let bar = div()
        .w_full()
        .flex_shrink_0()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(p.line)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(204.0)).flex_shrink_0().child(spans))
                .child(steps)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .child(page.title()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .children(to_today)
                .child(div().w(px(176.0)).flex_shrink_0().child(groups))
                .children(new_event)
                .child(icon_btn(
                    "events-page-close",
                    Lucide::X,
                    "Close Events",
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| st_close.update(cx, |s, cx| s.close_events_page(cx)),
                )),
        );

    // The month: a grid of its weeks, each day with a dot for each of its
    // events, up to three.
    let grid = (page.span == Span::Month).then(|| {
        let weeks = month_weeks(page.month);
        let (first, last) = (weeks[0][0], weeks[weeks.len() - 1][6]);
        let marked = events_in(&calendars, &rooms, page.group.as_deref(), first, last);
        let heads = week_of(first).map(|day| {
            div()
                .flex_1()
                .pb_1()
                .flex()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(day.format("%a").to_string())
        });
        let rows = weeks.into_iter().map(|week| {
            div().w_full().flex().children(week.map(|day| {
                let chosen = day == page.chosen;
                let within = day.month() == page.month.month();
                let dots = marked.get(&day).map_or(0, |on_day| on_day.len().min(3));
                let st = store.clone();
                let hover = p.row_hover;
                div().flex_1().p_0p5().child(
                    div()
                        .id(SharedString::from(format!("events-page-day-{day}")))
                        .w_full()
                        .h(px(44.0))
                        .rounded(p.scaled_radius(rems(0.5)))
                        .border_1()
                        .border_color(if day == today && !chosen {
                            p.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .when(chosen, |d| d.bg(p.accent))
                        .when(!chosen, |d| d.hover(move |d| d.bg(hover)))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_0p5()
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            st.update(cx, |s, cx| {
                                s.change_events_page(|page| page.choose(day), cx);
                            });
                        })
                        .child(
                            div()
                                .text_xs()
                                .when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .text_color(if chosen {
                                    p.on_accent
                                } else if within {
                                    p.text
                                } else {
                                    p.faint
                                })
                                .child(day.day().to_string()),
                        )
                        .child(div().h(px(4.0)).flex().items_center().gap_0p5().children(
                            (0..dots).map(|_| {
                                div().size(px(4.0)).rounded_full().bg(if chosen {
                                    p.on_accent
                                } else {
                                    p.accent
                                })
                            }),
                        )),
                )
            }))
        });
        div()
            .w_full()
            .p_2()
            .rounded(p.scaled_radius(rems(0.75)))
            .bg(p.sunken)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(div().w_full().flex().children(heads))
            .children(rows)
    });

    // The events of the chosen day, or of each day of its week.
    let days = page.days();
    let listed = events_in(
        &calendars,
        &rooms,
        page.group.as_deref(),
        days[0],
        days[days.len() - 1],
    );
    let mut sections: Vec<AnyElement> = Vec::new();
    if page.span == Span::Week && listed.is_empty() {
        sections.push(note("No events this week.", &p));
    }
    let mut ix = 0usize;
    for day in &days {
        let is_today = *day == today;
        let mut heading = day_name(*day).to_uppercase();
        if is_today {
            heading.push_str(" · TODAY");
        }
        sections.push(
            div()
                .w_full()
                .pt_2()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(if is_today { p.text } else { p.muted })
                .child(heading)
                .into_any_element(),
        );
        let on_day = listed.get(day);
        if on_day.is_none() && page.span != Span::Week {
            sections.push(note("No events on this day.", &p));
        }
        for (event, place) in on_day.into_iter().flatten() {
            let key = (place.room.clone(), event.coordinate.clone());
            let open = page.open.as_ref() == Some(&key);
            let (st_toggle, st_go) = (store.clone(), store.clone());
            let (room, item) = (place.room.clone(), place.item.clone());
            let row = calendar::row(
                SharedString::from(format!("events-page-row-{ix}")),
                event,
                *day,
                Some(&place.group),
                now,
                twelve_hour,
                &p,
            )
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let key = key.clone();
                st_toggle.update(cx, |s, cx| {
                    s.change_events_page(
                        |page| page.open = (page.open.as_ref() != Some(&key)).then_some(key),
                        cx,
                    );
                });
            });
            sections.push(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_1()
                    // One that is over is still there to look at, and
                    // stands back from those to come.
                    .when(event.is_over(now), |d| d.opacity(0.6))
                    .child(div().flex_1().min_w_0().child(row))
                    .child(icon_btn(
                        SharedString::from(format!("events-page-go-{ix}")),
                        Lucide::ArrowUpRight,
                        "Open in its group",
                        false,
                        Side::Left,
                        &p,
                        move |_, cx| {
                            st_go.update(cx, |s, cx| {
                                s.events_page = None;
                                s.dispatch(
                                    Action::JumpInRoom {
                                        room: room.clone(),
                                        item: item.clone(),
                                    },
                                    cx,
                                );
                            });
                        },
                    ))
                    .into_any_element(),
            );
            if open {
                sections.push(
                    div()
                        .w_full()
                        .pl_2()
                        .pb_1()
                        .child(calendar::card_in(
                            store,
                            &place.room,
                            &format!("page-{ix}"),
                            event,
                            false,
                            &p,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            ix += 1;
        }
    }

    Some(
        div()
            .id("events-page")
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(p.chat)
            .flex()
            .flex_col()
            .child(bar)
            .child(
                div().flex_1().w_full().min_h_0().flex().flex_col().child(
                    SmoothScrollViewport::new("events-page-scroll-vp", &scroll).child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .w_full()
                                .max_w(px(672.0))
                                .px_4()
                                .py_3()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                // The month, its week or day, large above
                                // what is shown, as a calendar heads its page.
                                .child(
                                    div()
                                        .pb_1()
                                        .text_size(rems(1.75))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .child(page.title()),
                                )
                                .children(grid)
                                .children(sections)
                                .child(
                                    div().pt_3().text_size(px(10.0)).text_color(p.faint).child(
                                        "Every group's events, answered or not. A cancelled event is not shown here; it stays in its conversation.",
                                    ),
                                ),
                        ),
                    ),
                ),
            )
            .into_any_element(),
    )
}

fn note(text: &'static str, p: &HushroomPalette) -> AnyElement {
    div()
        .w_full()
        .py_2()
        .text_xs()
        .text_color(p.muted)
        .child(text)
        .into_any_element()
}

/// A group's name short enough for a button.
fn shortened(name: &str) -> String {
    const MOST: usize = 22;
    if name.chars().count() <= MOST {
        name.to_owned()
    } else {
        let mut short: String = name.chars().take(MOST - 1).collect();
        short.push('…');
        short
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600;
    const DAY: u64 = 24 * HOUR;
    /// A moment well inside a day wherever the tests run, so that a few
    /// hours either way stay within reach of it.
    const NOW: u64 = 1_800_000_000;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn room(id: &str, name: &str, direct: bool) -> Arc<ChatRoom> {
        Arc::new(crate::ui::tests::test_room(id, name, direct, 2))
    }

    fn listed(title: &str, start: u64) -> Listed {
        let (first_day, last_day) = CalendarEvent::local_days(start, None);
        Listed {
            event: Arc::new(CalendarEvent {
                title: title.to_owned(),
                start,
                first_day,
                last_day,
                ..Default::default()
            }),
            item: format!("row-{title}"),
        }
    }

    fn all_day(title: &str, first: NaiveDate, last: NaiveDate) -> Listed {
        Listed {
            event: Arc::new(CalendarEvent {
                title: title.to_owned(),
                all_day: true,
                first_day: first,
                last_day: last,
                ..Default::default()
            }),
            item: format!("row-{title}"),
        }
    }

    fn titles(on_day: Option<&OnDay>) -> Vec<(String, String)> {
        on_day
            .into_iter()
            .flatten()
            .map(|(event, place)| (event.title.clone(), place.group.clone()))
            .collect()
    }

    #[test]
    fn a_week_starts_on_its_sunday_and_a_month_shows_every_week_it_reaches_into() {
        // 9 December 2026 is a Wednesday.
        let week = week_of(day(2026, 12, 9));
        assert_eq!(week[0], day(2026, 12, 6));
        assert_eq!(week[6], day(2026, 12, 12));
        assert_eq!(week_of(day(2026, 12, 6))[0], day(2026, 12, 6));

        // December 2026 starts on a Tuesday and ends on a Thursday.
        let weeks = month_weeks(day(2026, 12, 1));
        assert_eq!(weeks.len(), 5);
        assert_eq!(weeks[0][0], day(2026, 11, 29));
        assert_eq!(weeks[4][6], day(2027, 1, 2));
        // February 2026 is four whole weeks, Sunday to Saturday.
        let weeks = month_weeks(day(2026, 2, 1));
        assert_eq!(weeks.len(), 4);
        assert_eq!(
            (weeks[0][0], weeks[3][6]),
            (day(2026, 2, 1), day(2026, 2, 28))
        );
        // August 2026 starts on a Saturday and reaches into six.
        assert_eq!(month_weeks(day(2026, 8, 1)).len(), 6);
    }

    #[test]
    fn stepping_moves_by_what_is_shown_and_today_is_offered_only_when_it_would_move() {
        let today = day(2026, 12, 9);
        let mut page = EventsPage::at(today, 0);
        assert_eq!(page.title(), "December 2026");
        assert!(page.at_today(today));

        // A month steps without moving the chosen day, as the web client's.
        page.step(true);
        assert_eq!((page.month, page.chosen), (day(2027, 1, 1), today));
        assert_eq!(page.title(), "January 2027");
        assert!(!page.at_today(today));
        page.step(false);
        page.step(false);
        assert_eq!(page.month, day(2026, 11, 1));
        // Choosing a day shows its month.
        page.choose(day(2026, 12, 31));
        assert_eq!(page.month, day(2026, 12, 1));
        assert!(!page.at_today(today));

        // A week moves the chosen day by seven, and its month with it.
        page.span = Span::Week;
        page.step(true);
        assert_eq!(
            (page.chosen, page.month),
            (day(2027, 1, 7), day(2027, 1, 1))
        );
        assert_eq!(page.days().len(), 7);
        assert_eq!(page.days()[0], day(2027, 1, 3));
        page.choose(day(2026, 12, 12));
        // Another day of today's week: today is in what shows.
        assert!(page.at_today(today));

        // A day moves by one.
        page.span = Span::Day;
        assert!(!page.at_today(today));
        page.step(false);
        assert_eq!(page.chosen, day(2026, 12, 11));
        assert_eq!(page.days(), [day(2026, 12, 11)]);
        assert!(page.title().starts_with("Friday, "));
    }

    #[test]
    fn every_groups_events_are_under_their_days_past_ones_too_and_narrow_to_one_group() {
        let rooms = [
            room("a", "builders", false),
            room("b", "Sam", true),
            room("c", "quiet", false),
        ];
        let today = clock::date(NOW).unwrap();
        let yesterday = today.pred_opt().unwrap();
        let calendars = BTreeMap::from([
            (
                "a".to_owned(),
                vec![
                    listed("Review", NOW + 2 * HOUR),
                    listed("Standup", NOW + HOUR),
                    listed("Retro", NOW - DAY),
                ],
            ),
            (
                "b".to_owned(),
                vec![all_day("Trip", yesterday, today.succ_opt().unwrap())],
            ),
            // A group that is no longer listed.
            ("gone".to_owned(), vec![listed("Elsewhere", NOW + HOUR)]),
        ]);
        let pair = |title: &str, group: &str| (title.to_owned(), group.to_owned());

        let days = events_in(&calendars, &rooms, None, yesterday, today);
        // An all-day event comes first, then by the hour; an event of
        // several days is under each of them that was asked for.
        assert_eq!(
            titles(days.get(&today)),
            [
                pair("Trip", "@Sam"),
                pair("Standup", "#builders"),
                pair("Review", "#builders"),
            ]
        );
        assert_eq!(
            titles(days.get(&yesterday)),
            [pair("Trip", "@Sam"), pair("Retro", "#builders")]
        );
        assert_eq!(days.len(), 2);

        // Narrowed to one group, the others' are gone.
        let days = events_in(&calendars, &rooms, Some("b"), yesterday, today);
        assert_eq!(titles(days.get(&today)), [pair("Trip", "@Sam")]);

        // The button counts what is still to come, in the listed groups.
        assert_eq!(count(&calendars, &rooms, NOW), 3);
    }

    #[test]
    fn a_cancelled_event_is_left_out_and_one_that_lasts_for_ever_is_counted_for_the_days_asked() {
        let rooms = [room("a", "builders", false)];
        let today = clock::date(NOW).unwrap();
        let cancelled = Listed {
            event: Arc::new(CalendarEvent {
                cancelled: true,
                ..(*listed("Called off", NOW + HOUR).event).clone()
            }),
            item: "row-cancelled".to_owned(),
        };
        let calendars = BTreeMap::from([(
            "a".to_owned(),
            vec![
                cancelled,
                all_day("Always", day(100, 1, 1), day(9999, 12, 31)),
            ],
        )]);
        let last = today.checked_add_days(Days::new(41)).unwrap();
        let days = events_in(&calendars, &rooms, None, today, last);
        assert_eq!(days.len(), 42);
        assert!(days.values().all(|on_day| on_day.len() == 1));
        assert_eq!(count(&calendars, &rooms, NOW), 1);
        assert!(events_in(&BTreeMap::new(), &rooms, None, today, last).is_empty());
    }
}
