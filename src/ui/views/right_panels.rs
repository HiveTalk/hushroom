//! Right-hand contextual panels:
//! - Member List (`app.state.lists_members() && !store.layout.members_hidden`)
//! - DM Profile Panel (`app.state.one_to_one() && !store.layout.profile_panel_hidden`)
//! - Active Search Results Panel (`app.state.search_shown()`, shown only while a header search is active)

use std::time::Duration;

use kit::base::resolve_viewport;
use kit::icons::{Icon, Lucide};
use kit::primitives::{DragAxis, PointerDrag, Side, TransitionExt};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardDensity, ContextMenu,
    DropdownMenuItem,
};
use gpui::{
    anchored, deferred, point, rems, App, Entity, FontWeight, MouseButton, SharedString, Window,
    div, prelude::*, px,
};
use hushroom_core::{
    application::Action,
    chat::{self, ChatMember, Role, CordnCommand},
};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{
        calendar, call_stage, group_details,
        common::{
            SegmentedTab, copy_with_toast, file_export_available, icon_btn, nostr_profile_url,
            render_avatar, save_file_async, segmented_tabs, short_id,
            should_show_inline_inspector,
        },
    },
};

/// Whether any right-inspector panel is open, regardless of layout mode.
pub fn inspector_panel_open(store: &HushroomStore) -> bool {
    store.message_details.is_some()
        || (store.app.state.lists_members() && !store.layout.members_hidden)
        || (store.app.state.one_to_one().is_some() && !store.layout.profile_panel_hidden)
}

/// Whether the inspector must render as an overlay because the window is too
/// narrow for the inline panel (and no search results are claiming it).
pub fn inspector_overlay_open(store: &HushroomStore, width_px: f32) -> bool {
    inspector_panel_open(store)
        && !should_show_inline_inspector(
            width_px,
            store.app.state.search_shown().is_some(),
            true,
        )
}

/// Closes whichever inspector panel is open; used by the overlay scrim and
/// the root Escape/Back chain.
pub fn close_inspector(store: &mut HushroomStore) {
    store.message_details = None;
    store.layout.members_hidden = true;
    store.layout.profile_panel_hidden = true;
}

fn render_right_panels_inner(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let resizing_state = window.use_keyed_state("right-panel-resizing", cx, |_, _| false);
    let is_resizing = *resizing_state.read(cx);

    let (
        scroll_state,
        width_px,
        search_shown,
        lists_members,
        members_hidden,
        members,
        one_to_one,
        profile_hidden,
        panel_profile,
        selected_room,
        admin_rooms,
        room_details,
        room_description,
        pictures,
    ) = {
        let s = store.read(cx);
        let admin_rooms = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| sc.admin_rooms.clone())
            .unwrap_or_default();
        let selected_room = s.app.state.selected_room().cloned();
        let (room_details, room_description) = selected_room
            .as_ref()
            .zip(s.app.state.cordn.as_ref())
            .map(|(room, sc)| {
                (
                    sc.room_details.get(&room.id).cloned(),
                    sc.room_descriptions.get(&room.id).cloned().unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        (
            s.right_panel_scroll.clone(),
            s.layout.members_px(),
            s.app.state.search_shown().cloned(),
            s.app.state.lists_members(),
            s.layout.members_hidden,
            s.app.state.members.clone(),
            s.app.state.one_to_one().cloned(),
            s.layout.profile_panel_hidden,
            s.app.state.panel_profile.as_ref().map(|pv| pv.profile.clone()),
            selected_room,
            admin_rooms,
            room_details,
            room_description,
            s.app.state.pictures.clone(),
        )
    };

    let details = {
        let s = store.read(cx);
        s.message_details.as_ref().and_then(|item| {
            let msg = s.app.state.messages.iter().find(|m| &m.item == item)?.clone();
            let avatar = s
                .app
                .state
                .person(&msg.sender)
                .and_then(|m| m.avatar)
                .or_else(|| msg.avatar.clone());
            Some((msg, avatar))
        })
    };

    let vp = resolve_viewport(window, cx);
    let panel_visible = details.is_some()
        || search_shown.is_some()
        || (lists_members && !members_hidden)
        || (one_to_one.is_some() && !profile_hidden);
    if !panel_visible {
        return div().into_any_element();
    }
    // Narrow windows cannot fit the inline inspector, so the wrapper renders
    // the panel as a right-docked overlay instead.
    let overlay_mode = !should_show_inline_inspector(
        vp.width_px,
        search_shown.is_some(),
        panel_visible,
    );

    let panel_w = if overlay_mode {
        (vp.width_px * 0.86).clamp(280.0, 460.0)
    } else {
        width_px
            .clamp(192.0, 460.0)
            .min((vp.width_px * 0.48).max(192.0))
    };
    let make_resize_handle = || {
        if overlay_mode {
            return div().into_any_element();
        }
        let resize_start = resizing_state.clone();
        let resize_end = resizing_state.clone();
        let store_resize = store.clone();
        let store_resize_done = store.clone();
        let handle_bar = div()
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(2.0))
                    .h_full()
                    .bg(if is_resizing {
                        p.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(move |st| st.bg(p.accent.opacity(0.65))),
            );
        let drag_handle = PointerDrag::new("right-panel-resize-handle", handle_bar)
            .axis(DragAxis::Horizontal)
            .on_drag_start(move |_, _, cx| {
                resize_start.update(cx, |r, _| *r = true);
            })
            .on_drag_move(move |frame, window, cx| {
                let win_w = f32::from(window.viewport_size().width);
                let next_w = (win_w - f32::from(frame.position.x)).clamp(192.0, 460.0);
                store_resize.update(cx, |st, cx| {
                    st.layout.members_width = Some(next_w);
                    cx.notify();
                });
            })
            .on_drag_end(move |_, cx| {
                resize_end.update(cx, |r, _| *r = false);
                store_resize_done.update(cx, |st, cx| {
                    st.schedule_save_layout(cx);
                    cx.notify();
                });
            });
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-3.0))
            .w(px(6.0))
            .child(drag_handle)
            .into_any_element()
    };

    // Message details (the "Info" hover action) take the pane until closed.
    if let Some((msg, avatar_url)) = details {
        let avatar =
            avatar_url.and_then(|u| store.read(cx).images.get_or_queue(&u, &pictures));
        let st_close = store.clone();
        let raw = serde_json::to_string_pretty(&serde_json::json!({
            "id": msg.id,
            "sender": msg.sender,
            "author": msg.author,
            "timestamp": msg.timestamp,
            "time": msg.time,
            "body": msg.body,
            "edited": msg.edited,
            "own": msg.own,
            "has_reply": msg.reply.is_some(),
            "reactions": msg.reactions.len(),
            "attachments": msg.attachments.len(),
        }))
        .unwrap_or_default();
        let raw_copy = raw.clone();
        let ts = msg.timestamp;
        let when = format!("{}, {}", hushroom_core::clock::day(ts), hushroom_core::clock::time(ts));
        let label = |text: &'static str| {
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.muted)
                .child(text)
        };
        let field = |text: &'static str, value: String| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .child(label(text))
                .child(div().text_sm().text_color(p.text).child(value))
        };
        let author = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_1()
            .child(label("AUTHOR"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(render_avatar(avatar, &msg.author, 22.0, None, None, p.panel, &p))
                    .child(div().text_sm().text_color(p.text).child(msg.author.clone())),
            );
        let card = || {
            div()
                .w_full()
                .p_3()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .flex_col()
                .gap_3()
        };
        return div()
            .id("message-details-panel")
            .relative()
            .w(px(panel_w))
            .h_full()
            .flex_shrink_0()
            .bg(p.panel)
            .border_l_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(make_resize_handle())
            .child(
                div()
                    .w_full()
                    .h(px(44.0))
                    .px_3()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child("Message details"),
                    )
                    .child(icon_btn(
                        "message-details-close",
                        Lucide::X,
                        "Close",
                        false,
                        Side::Bottom,
                        &p,
                        move |_, cx| {
                            st_close.update(cx, |s, cx| {
                                s.message_details = None;
                                cx.notify();
                            });
                        },
                    )),
            )
            .child(
                div().flex_1().w_full().min_h_0().flex().flex_col().child(
                    SmoothScrollViewport::new("message-details-scroll-vp", &scroll_state).child(
                        div()
                            .w_full()
                            .p_2p5()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                card()
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p.text)
                                                    .child(msg.author.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.muted)
                                                    .child(msg.time.clone()),
                                            ),
                                    )
                                    .child(
                                        div().text_sm().text_color(p.text).child(msg.body.clone()),
                                    ),
                            )
                            .child(
                                card()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(p.text)
                                            .child("Advanced"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_3()
                                            .child(author)
                                            .child(field("TIME", when)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_3()
                                            .child(field(
                                                "STATUS",
                                                if msg.edited { "Edited" } else { "Original" }
                                                    .to_owned(),
                                            ))
                                            .child(field(
                                                "DELIVERY",
                                                if msg.own { "Sent" } else { "Received" }
                                                    .to_owned(),
                                            )),
                                    ),
                            )
                            .child(
                                card()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p.text)
                                                    .child("Raw event envelope"),
                                            )
                                            .child(icon_btn(
                                                "message-details-copy",
                                                Lucide::Copy,
                                                "Copy envelope",
                                                false,
                                                Side::Bottom,
                                                &p,
                                                move |_, cx| {
                                                    copy_with_toast(
                                                        "event envelope",
                                                        raw_copy.clone(),
                                                        cx,
                                                    )
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_xs()
                                            .font_family("Menlo")
                                            .text_color(p.secondary)
                                            .child(raw.to_string()),
                                    ),
                            ),
                    ),
                ),
            )
            .into_any_element();
    }

    // Active header search results overlay the member list until cleared
    if let Some(search) = search_shown {
        let st_close = store.clone();
        let st_more = store.clone();
        let st_scope = store.clone();
        // A result from every conversation says which one it is in.
        let (scope_offered, room_names) = {
            let state = &store.read(cx).app.state;
            let names: std::collections::HashMap<String, SharedString> = if search.everywhere {
                state
                    .rooms
                    .iter()
                    .map(|room| (room.id.clone(), SharedString::from(room.name.clone())))
                    .collect()
            } else {
                Default::default()
            };
            (state.searches_everywhere(), names)
        };
        return div()
            .id("search-panel")
            .relative()
            .w(px(panel_w))
            .h_full()
            .flex_shrink_0()
            .bg(p.panel)
            .border_l_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(make_resize_handle())
            .child(
                div()
                    .w_full()
                    .h(px(44.0))
                    .px_3()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child(format!("Search · {} Results", search.total)),
                    )
                    .child(icon_btn(
                        "search-panel-close",
                        Lucide::X,
                        "Close Search & Return to Members",
                        false,
                        Side::Bottom,
                        &p,
                        move |_, cx| {
                            st_close.update(cx, |s, cx| {
                                s.search_input.update(cx, |i, cx| i.set_content("", cx));
                                s.dispatch(Action::Search(String::new()), cx);
                            });
                        },
                    )),
            )
            .when(scope_offered, |d| {
                d.child(div().w_full().px_2p5().pt_2().child(segmented_tabs(
                    "search-scope-tabs",
                    vec![
                        SegmentedTab::new("search-scope-here", "This chat", !search.everywhere),
                        SegmentedTab::new("search-scope-all", "All chats", search.everywhere),
                    ],
                    &p,
                    move |idx, _, cx| {
                        st_scope.update(cx, |s, cx| {
                            s.dispatch(Action::SearchEverywhere(idx == 1), cx);
                        });
                    },
                )))
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        SmoothScrollViewport::new("search-scroll-vp", &scroll_state).child(
                            div()
                                .w_full()
                                .p_2p5()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .when(search.loading && search.results.is_empty(), |d| {
                                    d.child(div().text_xs().text_color(p.muted).child("Searching..."))
                                })
                                .when_some(search.error.clone(), |d, error| {
                                    d.child(div().text_xs().text_color(p.danger).child(error))
                                })
                                .when(
                                    !search.loading
                                        && search.results.is_empty()
                                        && search.error.is_none(),
                                    |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(p.faint)
                                                .child("No matching messages found."),
                                        )
                                    },
                                )
                                .children(search.results.iter().enumerate().map(|(ix, hit)| {
                                    let st_jmp = store.clone();
                                    let r_id = hit.room.clone();
                                    let m_item = hit.message.item.clone();
                                    let in_room = room_names.get(&hit.room).cloned();
                                    div()
                                        .id(SharedString::from(format!("sr-hit-{ix}")))
                                        .w_full()
                                        .p_2()
                                        .rounded(p.scaled_radius(rems(0.375)))
                                        .bg(p.sunken)
                                        .border_1()
                                        .border_color(p.line)
                                        .hover(move |st| st.bg(p.hover))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            st_jmp.update(cx, |s, cx| {
                                                s.dispatch(
                                                    Action::JumpInRoom {
                                                        room: r_id.clone(),
                                                        item: m_item.clone(),
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(p.text)
                                                        .child(hit.message.author.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(p.faint)
                                                        // A result may be from any day.
                                                        .child(format!(
                                                            "{}, {}",
                                                            hushroom_core::clock::day(hit.message.timestamp),
                                                            hit.message.time
                                                        )),
                                                ),
                                        )
                                        .when_some(in_room, |d, name| {
                                            d.child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(p.muted)
                                                    .truncate()
                                                    .child(name),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.secondary)
                                                // A long message shows its start.
                                                .line_clamp(6)
                                                .child(hit.message.body.clone()),
                                        )
                                }))
                                .when(search.more(), |d| {
                                    d.child(
                                        Button::new("sr-more-btn", "Load More Results")
                                            .size(ButtonSize::Sm)
                                            .variant(ButtonVariant::Secondary)
                                            .disabled(search.loading)
                                            .on_click(move |_, _, cx| {
                                                st_more.update(cx, |s, cx| {
                                                    s.dispatch(Action::MoreResults, cx);
                                                });
                                            }),
                                    )
                                })

                        ),
                    ),
            )
            .into_any_element();
    }

    if lists_members && !members_hidden {
        let is_room_admin = selected_room.as_ref().is_some_and(|r| {
            let gid = r.id.strip_prefix("staircase:").unwrap_or(&r.id);
            admin_rooms.contains(&r.id) || admin_rooms.contains(gid)
        });
        let room_id = selected_room
            .as_ref()
            .map(|r| r.id.clone())
            .unwrap_or_default();

        // The admins the group names, where its details are known: what a
        // member's menu offers about them follows from it.
        let named_admins = room_details.as_ref().map(|d| d.admins.clone());
        let member_count = members
            .as_ref()
            .and_then(|m| m.as_ref().ok())
            .map(|list| list.len())
            .unwrap_or(0);
        // A group has three tabs: its members, its events and its details.
        // Which is in front is kept for the pane, not for each group.
        let tab_state = window.use_keyed_state("members-pane-tab", cx, |_, _| {
            group_details::PaneTab::Members
        });
        let tab = if room_details.is_some() {
            *tab_state.read(cx)
        } else {
            group_details::PaneTab::Members
        };
        let tabs = room_details.as_ref().map(|details| {
            let mut members_tab = SegmentedTab::new(
                "members-pane-tab-members",
                "Members",
                tab == group_details::PaneTab::Members,
            );
            members_tab.count = (member_count > 0).then_some(member_count as u64);
            let mut details_tab = SegmentedTab::new(
                "members-pane-tab-details",
                "Details",
                tab == group_details::PaneTab::Details,
            );
            details_tab.count = group_details::details_badge(details);
            let mut events_tab = SegmentedTab::new(
                "members-pane-tab-events",
                "Events",
                tab == group_details::PaneTab::Events,
            );
            let upcoming = calendar::upcoming_count(
                &store.read(cx).app.state.messages,
                calendar::now_seconds(),
            );
            events_tab.count = (upcoming > 0).then_some(upcoming as u64);
            let pick = tab_state.clone();
            div().w_full().px_2p5().pt_2p5().pb_1().child(segmented_tabs(
                "members-pane-tabs",
                vec![members_tab, events_tab, details_tab],
                &p,
                move |idx, _, cx| {
                    pick.update(cx, |tab, cx| {
                        *tab = group_details::PaneTab::ALL
                            .get(idx)
                            .copied()
                            .unwrap_or_default();
                        cx.notify();
                    });
                },
            ))
        });
        let events = room_details
            .as_ref()
            .filter(|_| tab == group_details::PaneTab::Events)
            .map(|_| calendar::render_tab(store, &room_id, &p, cx));
        let about = room_details
            .as_ref()
            .filter(|_| tab == group_details::PaneTab::Details)
            .map(|details| {
                let name = selected_room.as_ref().map(|r| r.name.as_str()).unwrap_or("");
                let mark =
                    group_details::group_mark(store.read(cx), Some(details), name, 28.0, &p);
                group_details::render(
                    store,
                    &room_id,
                    details,
                    mark,
                    name,
                    &room_description,
                    member_count,
                    is_room_admin,
                    &p,
                    cx,
                )
            });
        // Where an admin finds what can be done with a member.
        let admin_hint = (is_room_admin && room_details.is_some()).then(|| {
            div()
                .w_full()
                .px_3()
                .pt_2()
                .text_xs()
                .text_color(p.muted)
                .child("Right-click a member to make them an admin or remove them.")
        });

        let body: gpui::AnyElement = match members {
            None => div()
                .p_3()
                .text_xs()
                .text_color(p.muted)
                .child("Loading members...")
                .into_any_element(),
            Some(Err(err)) => div()
                .p_3()
                .text_xs()
                .text_color(p.danger)
                .child(err)
                .into_any_element(),
            Some(Ok(list)) => {
                let mut rows: Vec<gpui::AnyElement> = Vec::new();
                let mut current_group: Option<String> = None;
                for (mix, m) in list.iter().enumerate() {
                    let grp_name = m.group.clone().unwrap_or_else(|| match m.role {
                        Role::Admin => "Admins".to_owned(),
                        Role::Moderator => "Moderators".to_owned(),
                        Role::Member => "Members".to_owned(),
                    });
                    if current_group.as_deref() != Some(&grp_name) {
                        current_group = Some(grp_name.clone());
                        rows.push(
                            div()
                                .w_full()
                                .px_2()
                                .pt_3()
                                .pb_1()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.muted)
                                .child(grp_name.to_uppercase())
                                .into_any_element(),
                        );
                    }
                    rows.push(render_member_row(
                        store,
                        mix,
                        m,
                        &room_id,
                        is_room_admin,
                        named_admins.as_deref(),
                        &pictures,
                        &p,
                        cx,
                    ));
                }
                div().w_full().flex().flex_col().px_1p5().pb_3().children(rows).into_any_element()
            }
        };

        return div()
            .id("members-panel")
            .relative()
            .w(px(panel_w))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(make_resize_handle())
            .children(tabs)
            .child(
                SmoothScrollViewport::new("members-scroll-vp", &scroll_state).child(match about.or(events) {
                    Some(page) => page,
                    None => div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .children(admin_hint)
                        .child(body)
                        .into_any_element(),
                }),
            )
            .into_any_element();
    }

    if let Some(dm_room) = one_to_one
        && !profile_hidden
    {
        let title = panel_profile
            .as_ref()
            .map(|pr| pr.name.clone())
            .unwrap_or_else(|| dm_room.name.clone());
        let handle = panel_profile
            .as_ref()
            .map(|pr| pr.handle.clone())
            .or_else(|| dm_room.person.clone())
            .unwrap_or_default();
        let bio = panel_profile
            .as_ref()
            .map(|pr| pr.bio.clone())
            .unwrap_or_default();
        let avatar_url = panel_profile
            .as_ref()
            .and_then(|pr| pr.avatar.as_deref())
            .or(dm_room.avatar.as_deref());
        let avatar_img = avatar_url.and_then(|u| store.read(cx).images.get_or_queue(u, &pictures));

        let target_id = dm_room
            .person
            .clone()
            .unwrap_or_else(|| dm_room.id.clone());
        let is_self_dm =
            target_id.is_empty() || store.read(cx).app.state.is_cordn_self(&target_id);
        let dm_rid_call = dm_room.id.clone();
        let st_dm_call = store.clone();
        let handle_copy = handle.clone();
        let store_dm_sec = store.clone();
        return div()
            .id("dm-profile-panel")
            .relative()
            .w(px(panel_w))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(make_resize_handle())
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        SmoothScrollViewport::new("dm-profile-scroll-vp", &scroll_state).child(
                            div()
                                .p_3()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(68.0))
                                        .rounded_tl(p.scaled_radius(rems(0.5))).rounded_tr(p.scaled_radius(rems(0.5)))
                                        .bg(p.accent_soft),
                                )
                                .child(
                                    div()
                                        .mt(px(-42.0))
                                        .px_2()
                                        .child(render_avatar(
                                            avatar_img,
                                            &title,
                                            64.0,
                                            None,
                                            dm_room.presence,
                                            p.sidebar,
                                            &p,
                                        )),
                                )
                                .child(
                                    Card::compact()
                                        .density(CardDensity::Compact)
                                        .title(title.clone())
                                        .when(!handle.is_empty(), |c| c.description(short_id(&handle)))
                                        .when(!bio.is_empty(), |c| {
                                            c.child(div().text_xs().text_color(p.secondary).child(bio))
                                        })
                                        .footer(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap_1p5()
                                                .child(
                                                    Button::new("dm-prof-call", "Start Voice Call")
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Default)
                                                        .icon(Lucide::Phone)
                                                        .full_width(true)
                                                        .on_click(move |_, _, cx| {
                                                            st_dm_call.update(cx, |st, cx| {
                                                                st.dispatch(
                                                                    Action::RequestJoinVoice(
                                                                        dm_rid_call.clone(),
                                                                    ),
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .when(!handle.is_empty(), |d| {
                                                    d.child(
                                                        Button::new("dm-prof-copy", "Copy User Pubkey")
                                                            .size(ButtonSize::Xs)
                                                            .variant(ButtonVariant::Secondary)
                                                            .icon(Lucide::Copy)
                                                            .full_width(true)
                                                            .on_click(move |_, _, cx| {
                                                                copy_with_toast(
                                                                    "pubkey",
                                                                    handle_copy.clone(),
                                                                    cx,
                                                                );
                                                            }),
                                                    )
                                                })
                                                .when_some(nostr_profile_url(&target_id), |d, url| {
                                                    let store_fetch = store.clone();
                                                    let target_fetch = target_id.clone();
                                                    d.child(
                                                        Button::new("dm-prof-nostr", "View Nostr Profile")
                                                            .size(ButtonSize::Xs)
                                                            .variant(ButtonVariant::Secondary)
                                                            .icon(Lucide::ExternalLink)
                                                            .full_width(true)
                                                            .on_click(move |_, _, _| {
                                                                crate::ui::browser::open(&url);
                                                            }),
                                                    )
                                                    .child(
                                                        Button::new("dm-prof-fetch-nostr", "Fetch from nostr.at")
                                                            .size(ButtonSize::Xs)
                                                            .variant(ButtonVariant::Secondary)
                                                            .icon(Lucide::RefreshCw)
                                                            .full_width(true)
                                                            .on_click(move |_, _, cx| {
                                                                store_fetch.update(cx, |st, cx| {
                                                                    st.cordn_cmd(
                                                                        CordnCommand::FetchWebProfile {
                                                                            pubkey: target_fetch.clone(),
                                                                        },
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                })
                                                .child(
                                                    Button::new("dm-prof-sec", "Security & Invite QR")
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Ghost)
                                                        .icon(Lucide::Shield)
                                                        .full_width(true)
                                                        .on_click(move |_, _, cx| {
                                                            store_dm_sec.update(cx, |st, cx| {
                                                                st.open_security_modal(cx);
                                                            });
                                                        }),
                                                )
                                                .when(file_export_available(), |d| d.child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child({
                                                            let store_exp = store.clone();
                                                            let rid_exp = dm_room.id.clone();
                                                            let dm_name = title.clone();
                                                            Button::new("dm-prof-exp-md", "Export Chat (.md)")
                                                                .size(ButtonSize::Xs)
                                                                .variant(ButtonVariant::Secondary)
                                                                .icon(Lucide::Download)
                                                                .full_width(true)
                                                                .on_click(move |_, _, cx| {
                                                                    let safe_name: String = dm_name
                                                                        .chars()
                                                                        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                                                        .collect();
                                                                    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                                                                    let rid = rid_exp.clone();
                                                                    save_file_async(
                                                                        "Export Chat to Markdown",
                                                                        format!("hushroom-{safe_name}-{ts}.md"),
                                                                        &store_exp,
                                                                        cx,
                                                                        move |path, s, cx| {
                                                                            s.cordn_cmd(
                                                                                CordnCommand::ExportChannelHistory {
                                                                                    room: rid,
                                                                                    path,
                                                                                    as_markdown: true,
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                })
                                                        })
                                                        .child({
                                                            let store_exp = store.clone();
                                                            let rid_exp = dm_room.id.clone();
                                                            let dm_name = title.clone();
                                                            Button::new("dm-prof-exp-txt", "Export Chat (.txt)")
                                                                .size(ButtonSize::Xs)
                                                                .variant(ButtonVariant::Secondary)
                                                                .icon(Lucide::Download)
                                                                .full_width(true)
                                                                .on_click(move |_, _, cx| {
                                                                    let safe_name: String = dm_name
                                                                        .chars()
                                                                        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                                                        .collect();
                                                                    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                                                                    let rid = rid_exp.clone();
                                                                    save_file_async(
                                                                        "Export Chat to Text",
                                                                        format!("hushroom-{safe_name}-{ts}.txt"),
                                                                        &store_exp,
                                                                        cx,
                                                                        move |path, s, cx| {
                                                                            s.cordn_cmd(
                                                                                CordnCommand::ExportChannelHistory {
                                                                                    room: rid,
                                                                                    path,
                                                                                    as_markdown: false,
                                                                                },
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                })
                                                        }),
                                                )),
                                        ),
                                )
                                .when(!is_self_dm && dm_room.person.is_some(), |d| {
                                    let target_pk = target_id.clone();
                                    let st_pet = store.clone();
                                    let pet_in = store.read(cx).dm_petname_input.clone();
                                    d.child(
                                        div()
                                            .w_full()
                                            .p_2p5()
                                            .rounded(p.scaled_radius(rems(0.5)))
                                            .bg(p.sunken)
                                            .border_1()
                                            .border_color(p.line)
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.muted)
                                                    .child("Contact Nickname"),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        kit::text::Input::new("dm-petname-in")
                                                            .state(&pet_in)
                                                            .placeholder("Set private nickname..."),
                                                    )
                                                    .child(
                                                        Button::new("dm-set-petname-btn", "Save")
                                                            .size(ButtonSize::Xs)
                                                            .variant(ButtonVariant::Secondary)
                                                            .on_click(move |_, _, cx| {
                                                                let val = pet_in.read(cx).content.trim().to_owned();
                                                                st_pet.update(cx, |st, cx| {
                                                                    st.cordn_cmd(
                                                                        CordnCommand::SetPetname {
                                                                            pubkey: target_pk.clone(),
                                                                            petname: (!val.is_empty()).then_some(val),
                                                                        },
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    ),
                                            ),
                                    )
                                })
                                .when(!is_self_dm, |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .p_2p5()
                                            .rounded(p.scaled_radius(rems(0.5)))
                                            .bg(p.sunken)
                                            .border_1()
                                            .border_color(p.line)
                                            .child(call_stage::render_volume_popover_content(
                                                &target_id,
                                                &title,
                                                true,
                                                store,
                                                &p,
                                            )),
                                    )
                                }),
                        ),
                    ),
            )
            .into_any_element();
    }

    div().into_any_element()
}

/// Renders the right inspector. On windows too narrow for the inline panel it
/// becomes a right-docked overlay with a tap-to-dismiss scrim — the same
/// deferred-pass mechanism the compact drawer and settings sheet use, which
/// plain absolute layers cannot composite on gpui-mobile.
pub fn render_right_panels(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let panel = render_right_panels_inner(store, window, cx);
    let overlay = {
        let width_px = resolve_viewport(window, cx).width_px;
        inspector_overlay_open(store.read(cx), width_px)
    };
    if !overlay {
        return panel;
    }

    let layer_size = window.viewport_size();
    let store_scrim = store.clone();
    div()
        .absolute()
        .size_0()
        .child(
            deferred(
                anchored()
                    .position(point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("inspector-overlay-layer")
                            .relative()
                            .w(layer_size.width)
                            .h(layer_size.height)
                            .occlude()
                            .flex()
                            .child(
                                div()
                                    .id("inspector-overlay-scrim")
                                    .occlude()
                                    .flex_1()
                                    .h_full()
                                    .bg(gpui::black().opacity(0.45))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        move |_, _, cx| {
                                            store_scrim.update(cx, |s, cx| {
                                                close_inspector(s);
                                                cx.notify();
                                            });
                                        },
                                    ),
                            )
                            .child(panel),
                    ),
            )
            .with_priority(80),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_member_row(
    store: &Entity<HushroomStore>,
    ix: usize,
    member: &ChatMember,
    room_id: &str,
    is_room_admin: bool,
    named_admins: Option<&[String]>,
    pictures: &std::collections::HashMap<String, std::sync::Arc<chat::Picture>>,
    p: &HushroomPalette,
    cx: &mut App,
) -> gpui::AnyElement {
    let avatar_img = store.read(cx).resolve_peer_avatar_image(
        &member.id,
        member.avatar.as_deref(),
        None,
    );
    let _ = pictures;
    let st_click = store.clone();
    let st_dm = store.clone();
    let st_kick = store.clone();
    let uid_click = member.id.clone();
    let uid_dm = member.id.clone();
    let uid_copy = member.id.clone();
    let uid_kick = member.id.clone();
    let rid_kick = room_id.to_owned();
    let dm_coordinator = store
        .read(cx)
        .app
        .state
        .cordn
        .as_ref()
        .and_then(|sc| sc.room_details.get(room_id))
        .map(|details| details.coordinator.clone());
    let p_hover = p.hover;

    let name_color = member
        .color
        .map(gpui::rgb)
        .map(gpui::Hsla::from)
        .unwrap_or(p.secondary);

    let row = div()
        .id(SharedString::from(format!("member-row-{ix}")))
        .w_full()
        .px_2()
        .py_1p5()
        .rounded(p.scaled_radius(rems(0.375)))
        .flex()
        .items_center()
        .gap_2()
        .hover(move |st| st.bg(p_hover))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            st_click.update(cx, |s, cx| {
                s.dispatch(
                    Action::ShowProfile {
                        user: uid_click.clone(),
                        large: false,
                    },
                    cx,
                );
            });
        })
        .child(render_avatar(
            avatar_img,
            &member.name,
            30.0,
            None,
            member.presence,
            p.sidebar,
            p,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(name_color)
                                .truncate()
                                .child(member.name.clone()),
                        )
                        .when(member.role == Role::Admin, |d| {
                            d.child(Badge::new("Admin").variant(BadgeVariant::Outline))
                        }),
                )
                .when_some(member.activity.clone(), |d, act| {
                    d.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(p.muted)
                            .truncate()
                            .child(act),
                    )
                }),
        );

    let mut ctx = ContextMenu::new(SharedString::from(format!("member-ctx-{ix}")))
        .full_width(true)
        .trigger(row)
        .item(
            DropdownMenuItem::new("Start 1-on-1 DM")
                .icon(Lucide::MessageSquare)
                .on_click(move |_, cx| {
                    let coordinator = dm_coordinator.clone();
                    st_dm.update(cx, |s, cx| {
                        s.cordn_cmd(
                            CordnCommand::StartDm {
                                target: uid_dm.clone(),
                                coordinator,
                            },
                            cx,
                        );
                    });
                }),
        )
        .item(
            DropdownMenuItem::new("Copy Pubkey")
                .icon(Lucide::Copy)
                .on_click(move |_, cx| copy_with_toast("user pubkey", uid_copy.clone(), cx)),
        );

    let is_self = store.read(cx).app.state.is_cordn_self(&member.id);
    let admin_item = named_admins
        .and_then(|admins| group_details::admin_item(admins, &member.id, is_self, is_room_admin));
    if let Some(item) = admin_item {
        let st_admin = store.clone();
        let rid_admin = room_id.to_owned();
        let uid_admin = member.id.clone();
        ctx = ctx.separator().item(
            DropdownMenuItem::new(item.label())
                .icon(Lucide::Shield)
                .on_click(move |_, cx| {
                    st_admin.update(cx, |s, cx| {
                        s.cordn_cmd(
                            CordnCommand::SetMemberAdmin {
                                room: rid_admin.clone(),
                                member: uid_admin.clone(),
                                admin: item.makes_admin(),
                            },
                            cx,
                        );
                    });
                }),
        );
    }

    if is_room_admin && !is_self {
        ctx = ctx.separator().item(
            DropdownMenuItem::new("Remove from Group")
                .icon(Lucide::Trash2)
                .destructive(true)
                .on_click(move |_, cx| {
                    st_kick.update(cx, |s, cx| {
                        s.cordn_cmd(
                            CordnCommand::RemoveMember {
                                room: rid_kick.clone(),
                                member: uid_kick.clone(),
                            },
                            cx,
                        );
                    });
                }),
        );
    }

    ctx.into_any_element()
}

/// Right-side slide-out Chat Drawer (`call_chat_open == true`) for Voice & Video call channels,
/// animated via R0 element-scoped `TransitionExt::with_transition`.
pub fn render_call_chat_drawer(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let (is_open, target_w, selected_room) = {
        let s = store.read(cx);
        (
            s.call_chat_open,
            s.layout.effective_call_chat_px(),
            s.app.state.selected_room().cloned(),
        )
    };

    let p = cx.global::<HushroomPalette>().clone();
    let resizing_state = window.use_keyed_state("call-chat-resizing", cx, |_, _| false);
    let is_resizing = *resizing_state.read(cx);
    let resize_start = resizing_state.clone();
    let resize_end = resizing_state;
    let store_resize = store.clone();
    let store_resize_done = store.clone();
    let st_close = store.clone();

    let room_title = selected_room
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "Channel Chat".to_owned());

    let handle_bar = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(2.0))
                .h_full()
                .bg(if is_resizing {
                    p.accent
                } else {
                    gpui::transparent_black()
                })
                .hover(move |st| st.bg(p.accent.opacity(0.65))),
        );
    let drag_handle = PointerDrag::new("call-chat-resize-handle", handle_bar)
        .axis(DragAxis::Horizontal)
        .on_drag_start(move |_, _, cx| {
            resize_start.update(cx, |r, _| *r = true);
        })
        .on_drag_move(move |frame, window, cx| {
            let win_w = f32::from(window.viewport_size().width);
            let next_w = (win_w - f32::from(frame.position.x)).clamp(280.0, 560.0);
            store_resize.update(cx, |st, cx| {
                st.layout.call_chat_width = Some(next_w);
                cx.notify();
            });
        })
        .on_drag_end(move |_, cx| {
            resize_end.update(cx, |r, _| *r = false);
            store_resize_done.update(cx, |st, cx| {
                st.schedule_save_layout(cx);
                cx.notify();
            });
        });

    let mut inner_drawer = div()
        .w(px(target_w))
        .h_full()
        .flex_shrink_0()
        .bg(p.chat)
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .h(px(48.0))
                .px_3()
                .flex_shrink_0()
                .bg(p.panel)
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(Lucide::MessageSquare).size(px(15.5)).color(p.muted))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(room_title),
                        ),
                )
                .child(icon_btn(
                    "call-chat-close",
                    Lucide::X,
                    "Close Chat",
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        st_close.update(cx, |s, cx| {
                            s.call_chat_open = false;
                            cx.notify();
                        });
                    },
                )),
        );

    if is_open {
        let timeline_el = super::timeline::render_timeline_with_options(store, false, window, cx);
        let composer_el = super::composer::render_composer(store, window, cx);
        inner_drawer = inner_drawer
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_drop({
                        let store = store.clone();
                        move |paths: &gpui::ExternalPaths, _, cx| {
                            super::composer::stage_dropped(&store, paths, cx)
                        }
                    })
                    .child(timeline_el),
            )
            .child(composer_el);
    }

    let target_pair = if is_open {
        (px(target_w), 1.0f32)
    } else {
        (px(0.0), 0.0f32)
    };

    div()
        .id("call-chat-drawer-outer")
        .relative()
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .when(is_open, |d| d.border_l_1().border_color(p.line))
        .flex()
        .child(inner_drawer)
        .when(is_open, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-3.0))
                    .w(px(6.0))
                    .child(drag_handle),
            )
        })
        .with_transition(
            "call-chat-drawer-r0",
            target_pair,
            Duration::from_millis(240),
            |d, (w, op)| d.w(w).opacity(op),
        )
        .into_any_element()
}
