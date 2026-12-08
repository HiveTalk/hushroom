//! The Events panel, opened from the window bar: what is coming up in every
//! group, by day. The Events tab of the members pane (`calendar.rs`) lists
//! one group's, from the conversation on screen; this lists them all, from
//! what the backend reads of each group's events.
//!
//! It hangs from the window bar and not from the side navigation, so that
//! it is where it is however the conversations beside it are laid out.

use std::{collections::BTreeMap, sync::Arc};

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, Window, anchored,
    deferred, div, point, prelude::*, px,
};
use hushroom_core::{application::Action, calendar_event::Listed, chat::ChatRoom, clock};
use kit::icons::{Icon, Lucide};
use kit::primitives::Side;
use kit::scroll::SmoothScrollViewport;

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        calendar::{self, DayOf},
        common::icon_btn,
    },
};

/// Where an event of the panel is: the room of its group, what the group is
/// called there, and the row of the conversation that shows the event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub room: String,
    pub group: String,
    pub item: String,
}

/// What the panel lists: the events of every listed conversation that are
/// neither cancelled nor over, soonest first and by day. A group that is no
/// longer listed, as after leaving it, has none here.
pub fn coming_up(
    calendars: &BTreeMap<String, Vec<Listed>>,
    rooms: &[Arc<ChatRoom>],
    now: u64,
) -> Vec<DayOf<Place>> {
    calendar::by_day(
        listed_rooms(calendars, rooms).flat_map(|(room, listed)| {
            let mark = if room.direct { '@' } else { '#' };
            let group = format!("{mark}{}", room.name);
            listed.iter().map(move |listed| {
                (
                    listed.event.clone(),
                    Place {
                        room: room.id.clone(),
                        group: group.clone(),
                        item: listed.item.clone(),
                    },
                )
            })
        }),
        now,
    )
}

/// How many events the panel lists, for the mark on its button. The window
/// bar asks each time it is drawn, so this counts without building the
/// list.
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

/// The groups that have events, each with its room when it is listed.
fn listed_rooms<'a>(
    calendars: &'a BTreeMap<String, Vec<Listed>>,
    rooms: &'a [Arc<ChatRoom>],
) -> impl Iterator<Item = (&'a ChatRoom, &'a Vec<Listed>)> {
    calendars.iter().filter_map(|(id, listed)| {
        let room = rooms.iter().find(|room| room.id == *id)?;
        Some((&**room, listed))
    })
}

impl HushroomStore {
    /// Opens the Events panel from its top, or closes it. It and the Inbox
    /// hang from the same place, so opening one closes the other.
    pub fn toggle_events_panel(&mut self, cx: &mut Context<Self>) {
        if self.events_panel_open {
            self.events_panel_open = false;
        } else {
            self.inbox_open = false;
            self.events_panel_scroll
                .update(cx, |scroll, _| scroll.set_scroll_y_synced(0.0));
            self.events_panel_open = true;
        }
        cx.notify();
    }
}

pub fn render(store: &Entity<HushroomStore>, window: &mut Window, cx: &mut App) -> AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let now = calendar::now_seconds();
    let (scroll, days, twelve_hour) = {
        let s = store.read(cx);
        if !s.events_panel_open {
            return div().into_any_element();
        }
        (
            s.events_panel_scroll.clone(),
            coming_up(&s.app.state.calendars, &s.app.state.rooms, now),
            s.layout.twelve_hour_clock,
        )
    };
    let today = clock::date(now);

    let mut rows: Vec<AnyElement> = Vec::new();
    let mut ix = 0usize;
    for (day, listed) in &days {
        rows.push(calendar::day_title(*day, today, &p));
        for (event, place) in listed {
            let st = store.clone();
            let (room, item) = (place.room.clone(), place.item.clone());
            rows.push(
                calendar::row(
                    SharedString::from(format!("events-panel-row-{ix}")),
                    event,
                    *day,
                    Some(&place.group),
                    now,
                    twelve_hour,
                    &p,
                )
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    st.update(cx, |s, cx| {
                        s.events_panel_open = false;
                        s.dispatch(
                            Action::JumpInRoom {
                                room: room.clone(),
                                item: item.clone(),
                            },
                            cx,
                        );
                    });
                })
                .into_any_element(),
            );
            ix += 1;
        }
    }

    let st_close = store.clone();
    let st_backdrop = store.clone();
    let viewport = window.viewport_size();
    let layer_h = (viewport.height - px(34.0)).max(px(0.0));

    let popout = div()
        .id("events-panel")
        .occlude()
        .overflow_hidden()
        .absolute()
        .top(px(6.0))
        .right_4()
        .w(px(420.0))
        .h(px(470.0))
        .rounded_xl()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .shadow_xl()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            div()
                .w_full()
                .px_3()
                .py_2p5()
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(Lucide::CalendarDays)
                                .size(px(15.0))
                                .color(p.accent),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .child("Events"),
                        ),
                )
                .child(icon_btn(
                    "events-panel-close-btn",
                    Lucide::X,
                    "Close Events",
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        st_close.update(cx, |s, cx| {
                            s.events_panel_open = false;
                            cx.notify();
                        });
                    },
                )),
        )
        .child(
            div().flex_1().w_full().min_h_0().flex().flex_col().child(
                SmoothScrollViewport::new("events-panel-scroll-vp", &scroll).child(
                    div()
                        .w_full()
                        .px_3()
                        .pt_1()
                        .pb_3()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .when(days.is_empty(), |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .py_6()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(
                                        "Nothing is coming up in any group. An event is posted from the + menu beside a group's message box.",
                                    ),
                            )
                        })
                        .children(rows)
                        .when(!days.is_empty(), |d| {
                            d.child(div().pt_2().text_size(px(10.0)).text_color(p.faint).child(
                                "Every group's events, answered or not. Choosing one opens it in its group.",
                            ))
                        }),
                ),
            ),
        );

    div()
        .absolute()
        .size_0()
        .child(
            deferred(
                anchored().position(point(px(0.0), px(34.0))).child(
                    div()
                        .id("events-panel-layer")
                        .relative()
                        .w(viewport.width)
                        .h(layer_h)
                        .child(
                            div()
                                .id("events-panel-backdrop")
                                .occlude()
                                .absolute()
                                .inset_0()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_backdrop.update(cx, |s, cx| {
                                        s.events_panel_open = false;
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(popout),
                ),
            )
            .with_priority(65),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushroom_core::calendar_event::CalendarEvent;

    const HOUR: u64 = 3_600;
    /// A moment well inside a day wherever the tests run, so that a few
    /// hours either way stay within reach of it.
    const NOW: u64 = 1_800_000_000;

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

    fn told(days: &[DayOf<Place>]) -> Vec<(String, String, String)> {
        days.iter()
            .flat_map(|(_, listed)| listed)
            .map(|(event, place)| (event.title.clone(), place.group.clone(), place.item.clone()))
            .collect()
    }

    #[test]
    fn every_groups_events_are_listed_together_soonest_first_under_their_groups_names() {
        let rooms = [
            room("a", "builders", false),
            room("b", "Sam", true),
            room("c", "quiet", false),
        ];
        let calendars = BTreeMap::from([
            (
                "a".to_owned(),
                vec![
                    listed("Review", NOW + 3 * HOUR),
                    listed("Standup", NOW + HOUR),
                ],
            ),
            ("b".to_owned(), vec![listed("Coffee", NOW + 2 * HOUR)]),
        ]);

        let days = coming_up(&calendars, &rooms, NOW);
        let row =
            |title: &str, group: &str| (title.to_owned(), group.to_owned(), format!("row-{title}"));
        assert_eq!(
            told(&days),
            [
                row("Standup", "#builders"),
                row("Coffee", "@Sam"),
                row("Review", "#builders"),
            ]
        );
        assert_eq!(count(&calendars, &rooms, NOW), 3);
        // Each leads to its own group's room.
        let rooms_led_to: Vec<&str> = days
            .iter()
            .flat_map(|(_, listed)| listed)
            .map(|(_, place)| place.room.as_str())
            .collect();
        assert_eq!(rooms_led_to, ["a", "b", "a"]);
    }

    #[test]
    fn an_event_that_is_over_cancelled_or_of_a_group_no_longer_listed_is_left_out() {
        let rooms = [room("a", "builders", false)];
        let cancelled = Listed {
            event: Arc::new(CalendarEvent {
                cancelled: true,
                ..(*listed("Called off", NOW + HOUR).event).clone()
            }),
            item: "row-cancelled".to_owned(),
        };
        let calendars = BTreeMap::from([
            (
                "a".to_owned(),
                vec![
                    // It was coming up when the group's events were read,
                    // and has started and ended since.
                    listed("Earlier", NOW - HOUR),
                    cancelled,
                    listed("Standup", NOW + HOUR),
                ],
            ),
            ("gone".to_owned(), vec![listed("Elsewhere", NOW + HOUR)]),
        ]);

        let days = coming_up(&calendars, &rooms, NOW);
        assert_eq!(
            told(&days),
            [(
                "Standup".to_owned(),
                "#builders".to_owned(),
                "row-Standup".to_owned()
            )]
        );
        assert_eq!(count(&calendars, &rooms, NOW), 1);
        assert!(coming_up(&BTreeMap::new(), &rooms, NOW).is_empty());
    }
}
