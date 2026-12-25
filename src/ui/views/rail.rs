//! 72px left-edge Coordinator / Server rail (`palette.rail`).
//! Top button = Direct Messages (2-member chats); middle = Coordinators (`staircase:coord:<pk>`);
//! bottom = Join / Create (`+`) and Inbox & Invitations.
//! All rail tiles share original Hushroom's consistent 12px squircle geometry (`42x42` inside `48px` rows).

use kit::base::StateStyle;
use kit::icons::{Icon, Lucide};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{ContextMenu, DropdownMenuItem, Pressable, Separator};
use gpui::{
    App, Entity, Role, SharedString, Window, div, prelude::*, px,
};
use hushroom_core::application::{Action, Navigation};

use crate::ui::{
    store::{JoinTab, SettingsSection, HushroomStore},
    theme::HushroomPalette,
    views::common::{
        attach_tooltip, copy_with_toast, fallback_avatar_color, initials, render_avatar_with_seed,
        unread_pill,
    },
};

/// Give coordinator fallbacks with the same initials clearly separated hues,
/// while keeping each color deterministic for the current coordinator order.
fn distinct_avatar_seed(
    name: &str,
    identity: &str,
    used_hues: &mut std::collections::HashMap<String, Vec<f32>>,
    p: &HushroomPalette,
) -> String {
    let initials = initials(name).to_string();
    let hues = used_hues.entry(initials).or_default();
    for suffix in 0..360 {
        let seed = if suffix == 0 {
            identity.to_owned()
        } else {
            format!("{identity}:{suffix}")
        };
        let hue = fallback_avatar_color(&seed, p).h;
        if hues.iter().all(|other| {
            let distance = (hue - *other).abs();
            distance.min(1.0 - distance) >= 0.09
        }) {
            hues.push(hue);
            return seed;
        }
    }
    identity.to_owned()
}

pub fn render_rail(
    store: &Entity<HushroomStore>,
    _window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();

    let (
        scroll_state,
        nav_is_dm,
        selected_server,
        dm_unread,
        dm_mentions,
        servers_snapshot,
        inbox_count,
        inbox_open,
        events_open,
        events_count,
    ) = {
        let s = store.read(cx);
        let nav_is_dm = matches!(s.app.state.navigation, Navigation::DirectMessages);
        let selected_server = match &s.app.state.navigation {
            Navigation::Server(id) => Some(id.clone()),
            Navigation::DirectMessages => None,
        };
        let dm_unread: u64 = s
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.direct && r.unread_badge())
            .map(|r| r.unread)
            .sum();
        let dm_mentions: u64 = s
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.direct && r.mention_badge())
            .map(|r| r.mentions)
            .sum();

        let pictures = &s.app.state.pictures;
        let mut used_avatar_hues = std::collections::HashMap::new();
        let servers_snapshot: Vec<_> = s
            .app
            .state
            .servers
            .iter()
            .enumerate()
            .map(|(coord_idx, srv)| {
                let mut unread_any = false;
                let mut mentions: u64 = 0;
                for ch_id in &srv.channels {
                    if let Some(room) = s.app.state.rooms.iter().find(|r| r.id == *ch_id) {
                        if room.unread_badge() {
                            unread_any = true;
                        }
                        if room.mention_badge() {
                            mentions = mentions.saturating_add(room.mentions);
                        }
                    }
                }
                let share_link = s
                    .app
                    .state
                    .cordn
                    .as_ref()
                    .and_then(|snap| {
                        let coord_pk = srv.id.strip_prefix("staircase:coord:");
                        coord_pk.and_then(|pk| {
                            snap.coordinators
                                .iter()
                                .find(|c| c.pubkey.eq_ignore_ascii_case(pk))
                                .and_then(|c| c.share_link.as_deref())
                                .map(|link| {
                                    hushroom_core::chat::restyle_coordinator_link(
                                        link,
                                        s.layout.invite_link_style,
                                        Some(s.layout.invite_link_custom.as_str()),
                                    )
                                })
                        })
                    });
                #[cfg(feature = "cordn")]
                let local_icon = srv
                    .id
                    .strip_prefix("staircase:coord:")
                    .and_then(|pk| s.coordinator_icon(pk));
                #[cfg(not(feature = "cordn"))]
                let local_icon = None;
                let icon_img = local_icon.or_else(|| {
                    srv.icon
                        .as_deref()
                        .and_then(|u| s.images.get_or_queue(u, pictures))
                });
                let color_seed =
                    distinct_avatar_seed(&srv.name, &srv.id, &mut used_avatar_hues, &p);
                (
                    srv.clone(),
                    coord_idx,
                    unread_any,
                    mentions,
                    share_link,
                    icon_img,
                    color_seed,
                )
            })
            .collect();
        let inbox_count = s.pending_invite_count() as u64
            + s.app
                .state
                .rooms
                .iter()
                .filter(|r| r.mention_badge() || (r.direct && r.unread_badge()))
                .count() as u64;
        let events_count = crate::ui::views::events_page::count(
            &s.app.state.calendars,
            &s.app.state.rooms,
            crate::ui::views::calendar::now_seconds(),
        ) as u64;
        (
            s.rail_scroll.clone(),
            nav_is_dm,
            selected_server,
            dm_unread,
            dm_mentions,
            servers_snapshot,
            inbox_count,
            s.inbox_open,
            s.events_page_showing(),
            events_count,
        )
    };

    let store_home = store.clone();
    let store_add = store.clone();
    let store_inbox = store.clone();
    let store_events = store.clone();

    let server_tiles: Vec<gpui::AnyElement> = servers_snapshot
        .into_iter()
        .map(|tile| {
            let (srv, coord_idx, unread_any, mentions, share_link, icon_img, color_seed) = tile;
            let active = selected_server.as_deref() == Some(srv.id.as_str());
            let srv_id = srv.id.clone();
            let srv_name = srv.name.clone();
            let coord_pk = srv_id
                .strip_prefix("staircase:coord:")
                .map(str::to_owned);

            let pill_h = if active {
                34.0
            } else if unread_any && !srv.muted {
                10.0
            } else {
                0.0
            };

            let store_click = store.clone();
            let store_ctx_read = store.clone();
            let store_ctx_create = store.clone();
            let store_ctx_sec = store.clone();
            let store_ctx_cfg = store.clone();

            let srv_id_click = srv_id.clone();
            let srv_id_read = srv_id.clone();
            let srv_id_create = srv_id.clone();
            let srv_id_sec = srv_id.clone();
            let name_for_tip = srv_name.clone();
            let id_base = format!("rail-srv-{coord_idx}");

            let tile = div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .when(pill_h > 0.0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(4.0))
                            .h(px(pill_h))
                            .rounded_r_full()
                            .bg(if active { p.accent } else { p.text }),
                    )
                })
                .child(attach_tooltip(
                    div()
                        .id(SharedString::from(format!("{id_base}-btn-wrap")))
                        .child(
                            Pressable::new(SharedString::from(format!("{id_base}-btn")))
                                .role(Role::Tab)
                                .aria_label(srv_name.clone())
                                .selected(active)
                                .state_style(
                                    StateStyle::new()
                                        .selected(|s| s.bg(p.active).border_color(p.accent)),
                                )
                                .w(px(44.0))
                                .h(px(44.0))
                                .p(px(1.0))
                                .rounded(p.scaled_radius(px(if active { 13.0 } else { 12.0 })))
                                .border_2()
                                .border_color(if active {
                                    p.accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .bg(if active {
                                    p.active
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, _, cx| {
                                    store_click.update(cx, |st, cx| {
                                        st.mobile_drawer_open = false;
                                        st.sidebar_scroll
                                            .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                                        st.dispatch(
                                            Action::Navigate(Navigation::Server(
                                                srv_id_click.clone(),
                                            )),
                                            cx,
                                        );
                                    });
                                })
                                .child(render_avatar_with_seed(
                                    icon_img,
                                    &srv_name,
                                    &color_seed,
                                    38.0,
                                    Some(9.5),
                                    None,
                                    p.rail,
                                    &p,
                                )),
                        ),
                    SharedString::from(format!("{id_base}-tip")),
                    name_for_tip,
                ))
                .when(mentions > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(0.0))
                            .child(unread_pill(mentions, true, &p)),
                    )
                });

            let mut menu = ContextMenu::new(SharedString::from(format!("{id_base}-ctx")))
                .full_width(true)
                .trigger(tile)
                .item(
                    DropdownMenuItem::new("Mark Coordinator Read")
                        .icon(Lucide::Check)
                        .on_click(move |_, cx| {
                            store_ctx_read.update(cx, |st, cx| {
                                st.dispatch(Action::MarkRead(srv_id_read.clone()), cx);
                            });
                        }),
                )
                .item(
                    DropdownMenuItem::new("Create Group Channel")
                        .icon(Lucide::Plus)
                        .on_click(move |_, cx| {
                            store_ctx_create.update(cx, |st, cx| {
                                st.dispatch(
                                    Action::Navigate(Navigation::Server(srv_id_create.clone())),
                                    cx,
                                );
                                st.join_tab = JoinTab::CreateGroup;
                                st.dispatch(Action::OpenJoinServer, cx);
                            });
                        }),
                )
                .item(
                    DropdownMenuItem::new("Security & Invite QR")
                        .icon(Lucide::Shield)
                        .on_click(move |_, cx| {
                            store_ctx_sec.update(cx, |st, cx| {
                                st.dispatch(
                                    Action::Navigate(Navigation::Server(srv_id_sec.clone())),
                                    cx,
                                );
                                st.open_security_modal(cx);
                            });
                        }),
                );

            if coord_pk.is_some() {
                let ci = coord_idx;
                menu = menu.item(
                    DropdownMenuItem::new("Coordinator Settings")
                        .icon(Lucide::SlidersHorizontal)
                        .on_click(move |_, cx| {
                            store_ctx_cfg.update(cx, |st, cx| {
                                st.selected_coordinator_idx = ci;
                                st.open_settings(SettingsSection::Coordinators, cx);
                            });
                        }),
                );
            }
            if let Some(link) = share_link {
                // With no web address chosen for links, what is copied is
                // the coordinator's nprofile, and is called that.
                let (label, what) = if link.starts_with("http") {
                    ("Copy Coordinator Link", "coordinator link")
                } else {
                    ("Copy Coordinator nprofile", "coordinator nprofile")
                };
                menu = menu.item(
                    DropdownMenuItem::new(label)
                        .icon(Lucide::Link)
                        .on_click(move |_, cx| {
                            copy_with_toast(what, link.clone(), cx);
                        }),
                );
            }

            menu.into_any_element()
        })
        .collect();

    let dm_pill_h = if nav_is_dm {
        34.0
    } else if dm_mentions > 0 || dm_unread > 0 {
        10.0
    } else {
        0.0
    };

    div()
        .id("server-rail")
        .w(px(72.0))
        .h_full()
        .flex_shrink_0()
        .bg(p.rail)
        .border_r_1()
        .border_color(p.edge)
        .py_2()
        .flex()
        .flex_col()
        .items_center()
        .gap_1p5()
        // Home / Direct Messages (strictly 2-member chats)
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .when(dm_pill_h > 0.0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(4.0))
                            .h(px(dm_pill_h))
                            .rounded_r_full()
                            .bg(if nav_is_dm { p.accent } else { p.text }),
                    )
                })
                .child(attach_tooltip(
                    div()
                        .id("rail-dm-btn-wrap")
                        .child(
                            Pressable::new("rail-dm-btn")
                                .role(Role::Tab)
                                .aria_label("Direct Messages")
                                .selected(nav_is_dm)
                                .state_style(
                                    StateStyle::new()
                                        .selected(|s| s.bg(p.active).border_color(p.accent)),
                                )
                                .w(px(42.0))
                                .h(px(42.0))
                                .rounded(p.scaled_radius(px(12.0)))
                                .bg(if nav_is_dm { p.active } else { p.raised })
                                .border_2()
                                .border_color(if nav_is_dm {
                                    p.accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, _, cx| {
                                    store_home.update(cx, |st, cx| {
                                        st.mobile_drawer_open = false;
                                        st.sidebar_scroll
                                            .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                                        st.dispatch(
                                            Action::Navigate(Navigation::DirectMessages),
                                            cx,
                                        );
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::MessageSquare)
                                        .size(px(19.0))
                                        .color(if nav_is_dm { p.accent } else { p.text }),
                                ),
                        ),
                    "rail-dm-tip",
                    "Direct Messages",
                ))
                .when(dm_mentions > 0 || dm_unread > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(0.0))
                            .child(unread_pill(
                                if dm_mentions > 0 { dm_mentions } else { dm_unread },
                                dm_mentions > 0,
                                &p,
                            )),
                    )
                }),
        )
        .child(div().w(px(32.0)).child(Separator::horizontal()))
        // Scrollable Coordinator / Server list
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("rail-scroll-vp", &scroll_state).child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(server_tiles),
                    ),
                ),
        )
        .child(div().w(px(32.0)).child(Separator::horizontal()))
        // Join / Create / Add Coordinator (+) — uniform 42x42 squircle inside 48px row
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .child(attach_tooltip(
                    div()
                        .id("rail-add-btn-wrap")
                        .child(
                            Pressable::new("rail-add-btn")
                                .role(Role::Button)
                                .aria_label("Join Invite, Create Group, Start DM, or Add Coordinator")
                                .w(px(42.0))
                                .h(px(42.0))
                                .rounded(p.scaled_radius(px(12.0)))
                                .bg(p.raised)
                                .border_2()
                                .border_color(gpui::transparent_black())
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, _, cx| {
                                    store_add.update(cx, |st, cx| {
                                        st.join_tab = JoinTab::JoinLink;
                                        st.dispatch(Action::OpenJoinServer, cx);
                                    });
                                })
                                .child(Icon::new(Lucide::Plus).size(px(19.0)).color(p.live)),
                        ),
                    "rail-join-tip",
                    "Join Invite, Create Group, Start DM, or Add Coordinator",
                )),
        )
        // Quick Inbox trigger on rail — uniform 42x42 squircle inside 48px row
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .when(inbox_open || inbox_count > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(4.0))
                            .h(px(if inbox_open { 28.0 } else { 10.0 }))
                            .rounded_r_full()
                            .bg(p.accent),
                    )
                })
                .child(attach_tooltip(
                    div()
                        .id("rail-inbox-btn-wrap")
                        .child(
                            Pressable::new("rail-inbox-btn")
                                .role(Role::Button)
                                .aria_label("Inbox & Invitations")
                                .selected(inbox_open)
                                .state_style(
                                    StateStyle::new()
                                        .selected(|s| s.bg(p.active).border_color(p.accent)),
                                )
                                .w(px(42.0))
                                .h(px(42.0))
                                .rounded(p.scaled_radius(px(12.0)))
                                .bg(if inbox_open { p.active } else { p.raised })
                                .border_2()
                                .border_color(if inbox_open {
                                    p.accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, _, cx| {
                                    store_inbox.update(cx, |st, cx| {
                                        st.toggle_inbox(cx);
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::Inbox).size(px(19.0)).color(
                                        if inbox_open || inbox_count > 0 {
                                            p.accent
                                        } else {
                                            p.secondary
                                        },
                                    ),
                                ),
                        ),
                    "rail-inbox-tip",
                    "Inbox & Invitations (Ctrl+I)",
                ))
                .when(inbox_count > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(0.0))
                            .child(unread_pill(inbox_count, true, &p)),
                    )
                }),
        )
        // Events: every group's calendar — uniform 42x42 squircle inside 48px row
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .when(events_open, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(4.0))
                            .h(px(28.0))
                            .rounded_r_full()
                            .bg(p.accent),
                    )
                })
                .child(attach_tooltip(
                    div()
                        .id("rail-events-btn-wrap")
                        .child(
                            Pressable::new("rail-events-btn")
                                .role(Role::Button)
                                .aria_label("Events: the calendar of every group")
                                .selected(events_open)
                                .state_style(
                                    StateStyle::new()
                                        .selected(|s| s.bg(p.active).border_color(p.accent)),
                                )
                                .w(px(42.0))
                                .h(px(42.0))
                                .rounded(p.scaled_radius(px(12.0)))
                                .bg(if events_open { p.active } else { p.raised })
                                .border_2()
                                .border_color(if events_open {
                                    p.accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, _, cx| {
                                    store_events.update(cx, |st, cx| {
                                        st.toggle_events_page(cx);
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::CalendarDays).size(px(19.0)).color(
                                        if events_open {
                                            p.accent
                                        } else {
                                            p.secondary
                                        },
                                    ),
                                ),
                        ),
                    "rail-events-tip",
                    "Events: the calendar of every group",
                ))
                .when(events_count > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(0.0))
                            .child(unread_pill(events_count, false, &p)),
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_initials_get_visibly_separated_fallback_colors() {
        let palette = HushroomPalette::default();
        let mut used = std::collections::HashMap::new();
        let first = distinct_avatar_seed(
            "Coordinator",
            &format!("staircase:coord:{}", "a".repeat(64)),
            &mut used,
            &palette,
        );
        let second = distinct_avatar_seed(
            "Coordinator",
            &format!("staircase:coord:{}", "b".repeat(64)),
            &mut used,
            &palette,
        );
        let first_hue = fallback_avatar_color(&first, &palette).h;
        let second_hue = fallback_avatar_color(&second, &palette).h;
        let distance = (first_hue - second_hue).abs();
        assert!(distance.min(1.0 - distance) >= 0.09);
    }
}
