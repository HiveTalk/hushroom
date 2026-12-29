//! Resizable sidebar column showing Direct Messages (`member_count == 2`) or
//! Coordinator `#channels` (`member_count != 2`), plus bottom `VoiceDock` and `AccountCard`.

use kit::base::StateStyle;
use kit::core::ActiveTheme;
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, ControlSize, DragAxis, PointerDrag, Popper, Side, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{
    Badge, BadgeVariant, ContextMenu, DropdownMenuItem, EmptyState, Popover, Pressable,
    SearchInput, Select, Text,
};
use gpui::{
    App, Entity, FontWeight, MouseButton, Role, SharedString, Window, div, prelude::*, px, rems, svg,
};
use hushroom_core::{
    application::{Action, Navigation},
    chat::{self, ChatRoom, Presence, CordnCommand},
    voice::{self, Quality},
    volume,
};

use crate::ui::{
    layout_prefs::SidebarLayout,
    store::{CallPopoverAnchor, JoinTab, SettingsSection, HushroomStore, device_rows},
    theme::HushroomPalette,
    views::{
        call_stage, chat_list,
        common::{
            TOUCH_ICON_BTN_PX, invite_copy_label,
            attach_tooltip, copy_with_toast, icon_btn, render_avatar, short_id, unread_pill,
        },
    },
};

pub fn render_left_navigation(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let resizing_state = window.use_keyed_state("sidebar-resizing", cx, |_, _| false);
    let is_resizing = *resizing_state.read(cx);
    let (width_px, sidebar_open, layout) = {
        let s = store.read(cx);
        (s.layout.sidebar_px(), s.sidebar_open, s.layout.sidebar_layout)
    };

    // The folder sections have no rail; closed, they fold to a column of
    // the chats in its place. The folder rail's list stays, as Signal's
    // does, and closing folds the rail of folders away instead.
    let rail_el = match layout {
        SidebarLayout::Coordinators => Some(super::rail::render_rail(store, window, cx)),
        SidebarLayout::FolderRail => {
            sidebar_open.then(|| chat_list::render_folder_rail(store, window, cx))
        }
        SidebarLayout::Sections => {
            (!sidebar_open).then(|| chat_list::render_avatar_column(store, window, cx))
        }
    };
    let rail_w = if rail_el.is_some() { 72.0 } else { 0.0 };
    let sidebar_open = sidebar_open || layout == SidebarLayout::FolderRail;
    let (sidebar_el, bottom_dock_el) = render_sidebar_and_dock(store, sidebar_open, false, window, cx);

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

    let drag_handle = PointerDrag::new("sidebar-resize-handle", handle_bar)
        .axis(DragAxis::Horizontal)
        .on_drag_start(move |_, _, cx| {
            resize_start.update(cx, |r, _| *r = true);
        })
        .on_drag_move(move |frame, _, cx| {
            let next_w = (f32::from(frame.position.x) - rail_w).clamp(220.0, 420.0);
            store_resize.update(cx, |st, cx| {
                st.layout.sidebar_width = Some(next_w);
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

    let total_w = if sidebar_open { rail_w + width_px } else { 72.0 };

    div()
        .id("left-nav-column")
        .relative()
        .w(px(total_w))
        .h_full()
        .flex_shrink_0()
        .bg(p.rail)
        .border_r_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .children(rail_el)
                .when(sidebar_open, |d| d.child(sidebar_el)),
        )
        .child(bottom_dock_el)
        .when(sidebar_open, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.0))
                    .w(px(6.0))
                    .child(drag_handle),
            )
        })
        .into_any_element()
}

pub fn render_compact_navigation_drawer(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let viewport = kit::base::resolve_viewport(window, cx);
    let drawer_w = 340.0f32.min((viewport.width_px - 32.0).max(260.0));
    let (safe_top, safe_bottom) = if cfg!(any(target_os = "android", target_os = "ios")) {
        (viewport.safe_area.top, viewport.safe_area.bottom)
    } else {
        (0.0, 0.0)
    };
    let rail_el = match store.read(cx).layout.sidebar_layout {
        SidebarLayout::Coordinators => Some(super::rail::render_rail(store, window, cx)),
        SidebarLayout::FolderRail => Some(chat_list::render_folder_rail(store, window, cx)),
        SidebarLayout::Sections => None,
    };
    let (sidebar_el, bottom_dock_el) = render_sidebar_and_dock(store, true, true, window, cx);

    div()
        .id("compact-nav-drawer")
        .w(px(drawer_w))
        .h_full()
        .overflow_hidden()
        .bg(p.rail)
        .border_r_1()
        .border_color(p.line)
        .shadow_2xl()
        .when(safe_top > 0.0, |d| d.pt(px(safe_top)))
        .when(safe_bottom > 0.0, |d| d.pb(px(safe_bottom)))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .children(rail_el)
                .child(sidebar_el),
        )
        .child(bottom_dock_el)
        .into_any_element()
}

#[allow(dead_code)]
pub fn render_sidebar(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    render_sidebar_and_dock(store, true, false, window, cx).0
}

fn render_sidebar_and_dock(
    store: &Entity<HushroomStore>,
    sidebar_open: bool,
    in_compact_drawer: bool,
    window: &mut Window,
    cx: &mut App,
) -> (gpui::AnyElement, gpui::AnyElement) {
    let p = cx.global::<HushroomPalette>().clone();
    let dev_pop_open = window.use_keyed_state("account-quick-dev-open", cx, |_, _| false);
    let coord_hdr_menu_open = window.use_keyed_state("coord-hdr-menu-open", cx, |_, _| false);

    let (
        scroll_state,
        width_px,
        nav,
        selected_room,
        rooms,
        pinned,
        server_info,
        categories,
        pictures,
        admin_rooms,
        own_name,
        own_npub,
        own_avatar_img,
        own_status,
        voice_state,
        join_muted,
        join_deafened,
        mics,
        speakers,
        sidebar_filter_input,
        filter_q,
    ) = {
        let s = store.read(cx);
        let nav = s.app.state.navigation.clone();
        let selected_room = s.app.state.selected.clone();
        let sidebar_filter_input = s.sidebar_filter_input.clone();
        let filter_q = sidebar_filter_input
            .read(cx)
            .content
            .trim()
            .to_ascii_lowercase();
        let scoped: Vec<ChatRoom> = match s.layout.sidebar_layout {
            SidebarLayout::Coordinators => s
                .app
                .state
                .scoped_rooms()
                .filter(|r| filter_q.is_empty() || r.name.to_ascii_lowercase().contains(&filter_q))
                .cloned()
                .collect(),
            SidebarLayout::Sections => chat_list::listed_rooms(&s.app.state, &filter_q),
            SidebarLayout::FolderRail => {
                chat_list::rail_rooms(&s.app.state, &s.chat_filter, &filter_q)
            }
        };
        let pinned = s.app.state.pinned.clone();
        let server_info = match &nav {
            Navigation::Server(id) => s.app.state.servers.iter().find(|srv| srv.id == *id).cloned(),
            Navigation::DirectMessages => None,
        };
        let categories = match (s.layout.sidebar_layout, &nav) {
            (SidebarLayout::Sections, _) => s.app.all_categories(),
            (SidebarLayout::FolderRail, _) => vec![],
            (SidebarLayout::Coordinators, Navigation::Server(id)) => s.app.categories(id),
            (SidebarLayout::Coordinators, Navigation::DirectMessages) => vec![],
        };
        let admin_rooms = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| sc.admin_rooms.clone())
            .unwrap_or_default();
        let own_npub = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| sc.npub.clone())
            .unwrap_or_default();
        let own_name = s
            .app
            .state
            .account_name
            .clone()
            .unwrap_or_else(|| "You".to_owned());
        let pictures = s.app.state.pictures.clone();
        let own_avatar_img = s
            .app
            .state
            .account_avatar
            .as_deref()
            .and_then(|url| s.images.get_or_queue(url, &pictures));
        let own_status = s
            .app
            .state
            .account_status
            .clone()
            .unwrap_or_else(|| {
                if s.app.state.preview {
                    "Local Preview".to_owned()
                } else {
                    short_id(&own_npub)
                }
            });
        let (join_muted, join_deafened) = HushroomStore::join_voice_state(&s.layout);
        (
            s.sidebar_scroll.clone(),
            s.layout.sidebar_px(),
            nav,
            selected_room,
            scoped,
            pinned,
            server_info,
            categories,
            pictures,
            admin_rooms,
            own_name,
            own_npub,
            own_avatar_img,
            own_status,
            s.app.state.voice.clone(),
            join_muted,
            join_deafened,
            s.devices.microphones.clone(),
            s.devices.speakers.clone(),
            sidebar_filter_input,
            filter_q,
        )
    };

    let (layout, layout_title, folder_place) = {
        let s = store.read(cx);
        let layout = s.layout.sidebar_layout;
        let title = match layout {
            SidebarLayout::FolderRail => chat_list::filter_title(&s.app.state, &s.chat_filter),
            _ => "Chats".to_owned(),
        };
        (layout, title, chat_list::folder_place(&s.app.state))
    };

    // Unified 48px Top Header Bar across DirectMessages and Coordinator Server modes
    let top_bar: gpui::AnyElement = if layout != SidebarLayout::Coordinators {
        chat_list::render_top_bar(store, layout, layout_title, &p, cx)
    } else { match &nav {
        Navigation::DirectMessages => {
            let store_sw = store.clone();
            let store_top_dm = store.clone();
            let dm_count = rooms.len();
            div()
                .w_full()
                .h(px(48.0))
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Icon::new(Lucide::MessageSquare)
                                .size(px(15.0))
                                .color(p.accent),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .truncate()
                                .child("Direct Messages"),
                        )
                        .when(dm_count > 0, |d| {
                            d.child(
                                Badge::new(dm_count.to_string()).variant(BadgeVariant::Secondary),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .child(icon_btn(
                            "sidebar-find-convo",
                            Lucide::Search,
                            "Quick Switcher (Ctrl+K)",
                            false,
                            Side::Bottom,
                            &p,
                            move |_, cx| {
                                store_sw.update(cx, |st, cx| {
                                    st.switcher_selected_idx = 0;
                                    st.dispatch(Action::ToggleSwitcher, cx);
                                });
                            },
                        ))
                        .child(icon_btn(
                            "dm-top-add-btn",
                            Lucide::Plus,
                            "Start 1-on-1 DM",
                            false,
                            Side::Bottom,
                            &p,
                            move |_, cx| {
                                store_top_dm.update(cx, |st, cx| {
                                    st.join_tab = JoinTab::NewDm;
                                    st.dispatch(Action::OpenJoinServer, cx);
                                });
                            },
                        )),
                )
                .into_any_element()
        }
        Navigation::Server(sid) => {
            let title = server_info
                .as_ref()
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Coordinator".to_owned());
            let coord_pk = sid.strip_prefix("staircase:coord:").map(str::to_owned);

            let store_new_grp = store.clone();
            let store_cfg = store.clone();
            let store_rediscover = store.clone();
            let coord_pk_red = coord_pk.clone();

            let menu_open = *coord_hdr_menu_open.read(cx);
            let menu_toggle_btn = coord_hdr_menu_open.clone();
            let menu_toggle_pop = coord_hdr_menu_open.clone();
            let menu_close_state = coord_hdr_menu_open.clone();
            let theme_pop = cx.theme().clone();
            let p_text = p.text;
            let p_muted = p.muted;

            let make_menu_item = |id: &'static str,
                                  label: SharedString,
                                  icon: Lucide,
                                  accent_icon: bool,
                                  on_select: std::rc::Rc<dyn Fn(&mut App)>|
             -> gpui::AnyElement {
                let close_state = menu_close_state.clone();
                let icon_col = if accent_icon { p.accent } else { p_muted };
                Pressable::new(id)
                    .role(Role::MenuItem)
                    .aria_label(label.clone())
                    .w_full()
                    .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 30.0 }))
                    .px_2p5()
                    .rounded(p.scaled_radius(rems(0.25)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p_text)
                    .on_click(move |_, _, cx| {
                        close_state.update(cx, |b, _| *b = false);
                        on_select(cx);
                    })
                    .child(Icon::new(icon).size(px(14.0)).color(icon_col))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .into_any_element()
            };

            // What a coordinator holds: its channels, and the upkeep of the
            // coordinator itself. Inviting is per channel and categories are
            // the account's, so neither is offered here.
            let store_new_voice_grp = store.clone();
            let mut menu_rows: Vec<gpui::AnyElement> = Vec::new();
            menu_rows.push(make_menu_item(
                "coord-hdr-new-text",
                "Create Text Channel".into(),
                Lucide::Plus,
                false,
                std::rc::Rc::new(move |cx| {
                    store_new_grp.update(cx, |st, cx| {
                        st.create_group_is_voice = false;
                        st.join_tab = JoinTab::CreateGroup;
                        st.dispatch(Action::OpenJoinServer, cx);
                    });
                }),
            ));
            menu_rows.push(make_menu_item(
                "coord-hdr-new-voice",
                "Create Live Voice / Video Channel".into(),
                Lucide::Volume2,
                false,
                std::rc::Rc::new(move |cx| {
                    store_new_voice_grp.update(cx, |st, cx| {
                        st.create_group_is_voice = true;
                        st.join_tab = JoinTab::CreateGroup;
                        st.dispatch(Action::OpenJoinServer, cx);
                    });
                }),
            ));
            if let Some(pk) = coord_pk {
                let pk_rediscover = coord_pk_red.unwrap_or_else(|| pk.clone());
                menu_rows.push(
                    div()
                        .my_1()
                        .h(px(1.0))
                        .w_full()
                        .bg(theme_pop.border)
                        .into_any_element(),
                );
                menu_rows.push(make_menu_item(
                    "coord-hdr-rediscover",
                    "Rediscover Relays".into(),
                    Lucide::Globe,
                    false,
                    std::rc::Rc::new(move |cx| {
                        store_rediscover.update(cx, |st, cx| {
                            st.cordn_cmd(
                                CordnCommand::RediscoverCoordinatorRelays {
                                    pubkey: pk_rediscover.clone(),
                                },
                                cx,
                            );
                        });
                    }),
                ));
                menu_rows.push(
                    div()
                        .my_1()
                        .h(px(1.0))
                        .w_full()
                        .bg(theme_pop.border)
                        .into_any_element(),
                );
                menu_rows.push(make_menu_item(
                    "coord-hdr-settings",
                    "Coordinator Settings".into(),
                    Lucide::SlidersHorizontal,
                    false,
                    std::rc::Rc::new(move |cx| {
                        store_cfg.update(cx, |st, cx| {
                            st.open_settings(SettingsSection::Coordinators, cx);
                        });
                    }),
                ));
            }

            let trigger = Pressable::new("coordinator-header-btn")
                .role(Role::Button)
                .aria_label(title.clone())
                .open(menu_open)
                .state_style(
                    StateStyle::new().open(|s| s.bg(p.active).border_color(p.line)),
                )
                .w_full()
                .h(px(48.0))
                .px_3()
                .rounded(p.scaled_radius(px(0.0)))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(p.line)
                .bg(if menu_open {
                    p.active
                } else {
                    gpui::transparent_black()
                })
                .on_click(move |_, _, cx| {
                    menu_toggle_btn.update(cx, |b, _| *b = !*b);
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(Lucide::Server).size(px(15.0)).color(p.accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p_text)
                                .truncate()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Icon::new(Lucide::ChevronDown).size(px(15.0)).color(p_muted)),
                );

            let popper = Popper::new("coordinator-header-pop")
                .open(menu_open)
                .full_width(true)
                .side(Side::Bottom)
                .align(Align::Start)
                .side_offset(px(4.0))
                .on_open_change(move |open, _, cx| {
                    menu_toggle_pop.update(cx, |b, _| *b = open);
                })
                .trigger(trigger)
                .content(move |win, _| {
                    let clamped_w =
                        px(244.0).min((win.viewport_size().width - px(24.0)).max(px(180.0)));
                    div()
                        .w(clamped_w)
                        .min_w_0()
                        .p_1()
                        .rounded(theme_pop.control_radius(theme_pop.radius_md()))
                        .border_1()
                        .border_color(theme_pop.border)
                        .bg(theme_pop.popover)
                        .text_color(theme_pop.popover_foreground)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(menu_rows)
                });

            div()
                .w_full()
                .h(px(48.0))
                .flex()
                .child(popper)
                .into_any_element()
        }
    } };

    // Room rows
    let mut list_items: Vec<gpui::AnyElement> = Vec::new();
    // Rooms a join request still waits on lead every layout's list; they
    // are not rooms yet, so they carry no nav, filter, unread or pin state.
    #[cfg(feature = "cordn")]
    if let Some(snapshot) = store.read(cx).app.state.cordn.as_ref() {
        for request in &snapshot.sent_join_requests {
            let name = request
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Room invitation".to_owned());
            let coordinator = request.coordinator.clone();
            let gid = request.gid.clone();
            let stop_store = store.clone();
            list_items.push(
                div()
                    .w_full()
                    .id(SharedString::from(format!(
                        "sent-join-{}-{}",
                        request.coordinator, request.gid
                    )))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child("Waiting to join"),
                            ),
                    )
                    .child(icon_btn(
                        format!("stop-waiting-{}-{}", request.coordinator, request.gid),
                        Lucide::X,
                        "Stop waiting for this room (an invitation may still arrive)",
                        false,
                        Side::Top,
                        &p,
                        move |_, cx| {
                            stop_store.update(cx, |st, cx| {
                                st.cordn_cmd(
                                    CordnCommand::StopWaitingForJoin {
                                        coordinator: coordinator.clone(),
                                        gid: gid.clone(),
                                    },
                                    cx,
                                );
                            });
                        },
                    ))
                    .into_any_element(),
            );
        }
    }
    if layout == SidebarLayout::Sections {
        render_section_items(
            store,
            &mut list_items,
            &rooms,
            &categories,
            folder_place.as_deref(),
            selected_room.as_deref(),
            &pinned,
            &pictures,
            &voice_state,
            &p,
            cx,
        );
    } else if layout == SidebarLayout::FolderRail {
        for (ix, room) in rooms.iter().enumerate() {
            let active = selected_room.as_deref() == Some(room.id.as_str());
            list_items.push(if room.direct {
                render_dm_row(store, ix, room, active, pinned.contains(&room.id), true, &pictures, &p, cx)
            } else {
                render_channel_row(store, ix, room, active, false, true, &voice_state, &p, cx)
            });
        }
        if rooms.is_empty() && (list_items.is_empty() || !filter_q.is_empty()) {
            let (empty_title, empty_desc) = if !filter_q.is_empty() {
                (
                    "No Matching Chats",
                    "Clear the filter above to see every chat here.",
                )
            } else {
                match store.read(cx).chat_filter {
                    chat_list::ChatFilter::All => (
                        "No Chats Yet",
                        "Join a room or start a direct message to begin.",
                    ),
                    chat_list::ChatFilter::Dms => (
                        "No Direct Messages",
                        "Start an encrypted 1-on-1 DM to message someone privately.",
                    ),
                    chat_list::ChatFilter::Groups => (
                        "No Groups Yet",
                        "Create a group or join one with a Cordn invite link.",
                    ),
                    chat_list::ChatFilter::Folder(_) => (
                        "No Chats Here",
                        "Put a group in this folder from its channel settings.",
                    ),
                }
            };
            list_items.push(
                div()
                    .w_full()
                    .p_2p5()
                    .child(
                        EmptyState::new(empty_title)
                            .icon(Lucide::MessageSquare)
                            .description(empty_desc),
                    )
                    .into_any_element(),
            );
        }
    } else {
    match &nav {
        Navigation::DirectMessages => {
            let store_new_dm = store.clone();
            list_items.push(
                div()
                    .w_full()
                    .px_3()
                    .pt_2p5()
                    .pb_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(rems(11.0 / 16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child("DIRECT MESSAGES"),
                    )
                    .child(icon_btn(
                        "dm-add-btn",
                        Lucide::Plus,
                        "Start 1-on-1 DM",
                        false,
                        Side::Top,
                        &p,
                        move |_, cx| {
                            store_new_dm.update(cx, |st, cx| {
                                st.join_tab = JoinTab::NewDm;
                                st.dispatch(Action::OpenJoinServer, cx);
                            });
                        },
                    ))
                    .into_any_element(),
            );

            if rooms.is_empty() {
                list_items.push(
                    div()
                        .w_full()
                        .p_2p5()
                        .child(
                            EmptyState::new(if filter_q.is_empty() {
                                "No Direct Messages"
                            } else {
                                "No matching DMs"
                            })
                            .icon(Lucide::MessageSquare)
                            .description(if filter_q.is_empty() {
                                "2-party Cordn MLS chats appear here automatically under the peer's username."
                            } else {
                                "Clear the filter above to see all direct messages."
                            }),
                        )
                        .into_any_element(),
                );
            } else {
                for (ix, room) in rooms.iter().enumerate() {
                    let active = selected_room.as_deref() == Some(room.id.as_str());
                    let is_pinned = pinned.contains(&room.id);
                    list_items.push(render_dm_row(
                        store,
                        ix,
                        room,
                        active,
                        is_pinned,
false,
                        &pictures,
                        &p,
                        cx,
                    ));
                }
            }
        }
        Navigation::Server(sid) => {
            let sid = sid.clone();
            let mut shown_any = false;
            if categories.is_empty() {
                let store_grp = store.clone();
                let store_voice_grp = store.clone();
                let store_cat_btn = store.clone();
                let sid_cat_btn = sid.clone();
                list_items.push(
                    div()
                        .w_full()
                        .px_3()
                        .pt_2p5()
                        .pb_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(rems(11.0 / 16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.muted)
                                .child("GROUP CHANNELS"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(icon_btn(
                                    "coord-create-cat-btn",
                                    Lucide::FolderPlus,
                                    "Create Category",
                                    false,
                                    Side::Top,
                                    &p,
                                    move |_, cx| {
                                        store_cat_btn.update(cx, |st, cx| {
                                            st.dispatch(
                                                Action::NewChannel {
                                                    place: sid_cat_btn.clone(),
                                                    kind: chat::ChannelKind::Category,
                                                },
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .child(icon_btn(
                                    "coord-create-voice-grp-btn",
                                    Lucide::Volume2,
                                    "Create Live Voice / Video Channel",
                                    false,
                                    Side::Top,
                                    &p,
                                    move |_, cx| {
                                        store_voice_grp.update(cx, |st, cx| {
                                            st.create_group_is_voice = true;
                                            st.join_tab = JoinTab::CreateGroup;
                                            st.dispatch(Action::OpenJoinServer, cx);
                                        });
                                    },
                                ))
                                .child(icon_btn(
                                    "coord-create-grp-btn",
                                    Lucide::Plus,
                                    "Create Group Channel",
                                    false,
                                    Side::Top,
                                    &p,
                                    move |_, cx| {
                                        store_grp.update(cx, |st, cx| {
                                            st.create_group_is_voice = false;
                                            st.join_tab = JoinTab::CreateGroup;
                                            st.dispatch(Action::OpenJoinServer, cx);
                                        });
                                    },
                                )),
                        )
                        .into_any_element(),
                );
                for (ix, room) in rooms.iter().enumerate() {
                    shown_any = true;
                    let active = selected_room.as_deref() == Some(room.id.as_str());
                    let is_admin = admin_rooms.contains(&room.id)
                        || room
                            .id
                            .strip_prefix("staircase:")
                            .is_some_and(|gid| admin_rooms.contains(gid));
                    list_items.push(render_channel_row(
                        store,
                        ix,
                        room,
                        active,
                        is_admin,
                        false,
                        &voice_state,
                        &p,
                        cx,
                    ));
                }
            } else {
                for (cix, cat) in categories.iter().enumerate() {
                    let (hdr_el, collapsed) =
                        render_category_header(store, &sid, &sid, cix, categories.len(), cat, &p, cx);
                    list_items.push(hdr_el);
                    if !collapsed {
                        for (ix, room) in rooms
                            .iter()
                            .enumerate()
                            .filter(|(_, r)| r.category == cat.name)
                        {
                            shown_any = true;
                            let active = selected_room.as_deref() == Some(room.id.as_str());
                            let is_admin = admin_rooms.contains(&room.id);
                            list_items.push(render_channel_row(
                                store,
                                ix,
                                room,
                                active,
                                is_admin,
                                false,
                                &voice_state,
                                &p,
                                cx,
                            ));
                        }
                    }
                }
                for (ix, room) in rooms
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !categories.iter().any(|c| c.name == r.category))
                {
                    shown_any = true;
                    let active = selected_room.as_deref() == Some(room.id.as_str());
                    let is_admin = admin_rooms.contains(&room.id);
                    list_items.push(render_channel_row(
                        store,
                        ix + 10_000,
                        room,
                        active,
                        is_admin,
                        false,
                        &voice_state,
                        &p,
                        cx,
                    ));
                }
            }

            if !shown_any {
                list_items.push(
                    div()
                        .w_full()
                        .p_2p5()
                        .child(
                            EmptyState::new(if filter_q.is_empty() {
                                "No Group Channels"
                            } else {
                                "No matching channels"
                            })
                            .icon(Lucide::Hash)
                            .description(if filter_q.is_empty() {
                                "Groups with 3+ members appear here under their Coordinator server."
                            } else {
                                "Clear the filter above to see all group channels."
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
    }
    }

    let in_call = voice_state.active();
    let shown_muted = if in_call { voice_state.muted } else { join_muted };
    let shown_deafened = if in_call {
        voice_state.deafened
    } else {
        join_deafened
    };
    let mute_tooltip: &'static str = if in_call {
        if shown_muted { "Unmute Microphone" } else { "Mute Microphone" }
    } else if shown_muted {
        "Start Calls Unmuted"
    } else {
        "Start Calls Muted"
    };
    let deafen_tooltip: &'static str = if in_call {
        if shown_deafened { "Undeafen" } else { "Deafen" }
    } else if shown_deafened {
        "Start Calls Undeafened"
    } else {
        "Start Calls Deafened"
    };
    let mic_options = device_rows(&mics, voice_state.microphone.as_deref());
    let spk_options = device_rows(&speakers, voice_state.speaker.as_deref());
    let mic_idx = voice_state
        .microphone
        .as_deref()
        .and_then(|id| mic_options.iter().position(|o| o.id == id))
        .or(Some(0));
    let spk_idx = voice_state
        .speaker
        .as_deref()
        .and_then(|id| spk_options.iter().position(|o| o.id == id))
        .or(Some(0));

    let store_copy_npub = store.clone();
    let npub_for_copy = own_npub.clone();
    let store_mute = store.clone();
    let store_deaf = store.clone();
    let store_settings = store.clone();
    let store_logout = store.clone();
    let store_logout_col = store.clone();
    let preview_mode = store.read(cx).app.state.preview;
    let store_mic_sel = store.clone();
    let store_spk_sel = store.clone();
    let mic_ids: Vec<String> = mic_options.iter().map(|o| o.id.clone()).collect();
    let spk_ids: Vec<String> = spk_options.iter().map(|o| o.id.clone()).collect();

    let mut mic_sel = Select::new("quick-mic-select", "Input Device").selected(mic_idx);
    for o in &mic_options {
        mic_sel = mic_sel.option(o.id.clone(), o.label.clone());
    }
    mic_sel = mic_sel.on_select(move |idx, _, cx| {
        if let Some(id) = mic_ids.get(idx).cloned() {
            store_mic_sel.update(cx, |st, cx| {
                st.dispatch(Action::Voice(voice::Command::Microphone(id)), cx);
            });
        }
    });

    let mut spk_sel = Select::new("quick-spk-select", "Output Device").selected(spk_idx);
    for o in &spk_options {
        spk_sel = spk_sel.option(o.id.clone(), o.label.clone());
    }
    spk_sel = spk_sel.on_select(move |idx, _, cx| {
        if let Some(id) = spk_ids.get(idx).cloned() {
            store_spk_sel.update(cx, |st, cx| {
                st.dispatch(Action::Voice(voice::Command::Speaker(id)), cx);
            });
        }
    });

    let voice_dock: Option<gpui::AnyElement> = voice_state.active().then(|| {
        let store_act_btn = store.clone();
        let store_cam = store.clone();
        let store_scr = store.clone();
        let store_noise = store.clone();
        let store_leave = store.clone();
        let store_share_voice = store.clone();
        let store_link_pop = store.clone();
        let store_share_pop = store.clone();
        let store_share_toggle = store.clone();
        let voice_room_for_share = voice_state.room.clone().unwrap_or_default();
        let voice_room_for_act = voice_state.room.clone();
        let (call_link_open, share_menu_open, activities_active, elapsed_text) = {
            let s = store.read(cx);
            let chess_here = s.chess_activity_open
                && s.chess_room_id.as_deref() == voice_state.room.as_deref();
            (
                s.call_link_anchor == Some(CallPopoverAnchor::Dock),
                s.share_menu_anchor == Some(CallPopoverAnchor::Dock),
                s.activities_modal_open || chess_here,
                s.call_elapsed_text(),
            )
        };
        let qual_color = match voice_state.link_quality {
            Quality::Fine | Quality::Unknown => p.live,
            Quality::Average => p.loud,
            Quality::Bad => p.danger,
        };
        let cam_on = voice_state.camera_phase != voice::CameraPhase::Off;
        let scr_on = voice_state.sharing.is_some();

        let pill_btn = |id: &'static str,
                        icon: Lucide,
                        tip: SharedString,
                        active: bool,
                        p: &HushroomPalette,
                        on_click: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
            let hover_bg = if active { p.accent } else { p.hover };
            div().flex_1().min_w_0().flex().child(attach_tooltip(
                div()
                    .id(id)
                    .w_full()
                    .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 30.0 }))
                    .rounded(p.scaled_radius(rems(0.375)))
                    .bg(if active { p.accent } else { p.raised })
                    .hover(move |st| st.bg(hover_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        on_click(window, cx);
                    })
                    .child(
                        Icon::new(icon)
                            .size(px(15.0))
                            .color(if active { p.on_accent } else { p.text }),
                    ),
                SharedString::from(format!("tip-{id}")),
                tip,
            ))
        };

        let share_btn_el: gpui::AnyElement = if scr_on {
            pill_btn(
                "voice-dock-share",
                Lucide::ScreenShareOff,
                "Stop Screen Share".into(),
                true,
                &p,
                Box::new(move |_, cx| {
                    store_scr.update(cx, |st, cx| {
                        st.dispatch(Action::Voice(voice::Command::StopLive), cx);
                    });
                }),
            )
            .into_any_element()
        } else {
            let share_content = call_stage::build_share_menu_content(store, &p, cx);
            let theme_pop = cx.theme().clone();
            let trigger_wrap = div()
                .id("voice-dock-share-trigger")
                .w_full()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    store_share_toggle.update(cx, |st, cx| {
                        let next_open = st.share_menu_anchor != Some(CallPopoverAnchor::Dock);
                        st.share_menu_anchor = next_open.then_some(CallPopoverAnchor::Dock);
                        if next_open {
                            st.refresh_share_sources(cx);
                        }
                        cx.notify();
                    });
                })
                .child(attach_tooltip(
                    div()
                        .id("voice-dock-share")
                        .w_full()
                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 30.0 }))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(if share_menu_open { p.active } else { p.raised })
                        .hover(move |st| st.bg(p.hover))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(Lucide::ScreenShare)
                                .size(px(15.0))
                                .color(if share_menu_open { p.accent } else { p.text }),
                        ),
                    "tip-voice-dock-share",
                    "Share Screen or Window",
                ));

            div()
                .flex_1()
                .min_w_0()
                .flex()
                .child(
                    Popper::new("voice-dock-share-pop")
                        .open(share_menu_open)
                        .full_width(true)
                        .side(Side::Top)
                        .align(Align::Center)
                        .side_offset(px(6.0))
                        .on_open_change(move |open, _, cx| {
                            store_share_pop.update(cx, |st, cx| {
                                st.share_menu_anchor = open.then_some(CallPopoverAnchor::Dock);
                                if open {
                                    st.refresh_share_sources(cx);
                                }
                                cx.notify();
                            });
                        })
                        .trigger(trigger_wrap)
                        .content(move |win, _| {
                            let clamped_w =
                                px(340.0).min((win.viewport_size().width - px(24.0)).max(px(180.0)));
                            div()
                                .w(clamped_w)
                                .min_w_0()
                                .p_4()
                                .rounded(theme_pop.control_radius(theme_pop.radius_lg()))
                                .border_1()
                                .border_color(theme_pop.border)
                                .bg(theme_pop.popover)
                                .text_color(theme_pop.popover_foreground)
                                .shadow_lg()
                                .child(share_content)
                        }),
                )
                .into_any_element()
        };

        let link_card_content = call_stage::build_call_link_card_content(store, &p, cx);

        div()
            .w_full()
            .px_2p5()
            .pt_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Popover::new("voice-dock-link-pop")
                                .full_width(true)
                                .open(call_link_open)
                                .side(Side::Top)
                                .align(Align::Start)
                                .width(px(310.0))
                                .on_open_change(move |open, _, cx| {
                                    store_link_pop.update(cx, |st, cx| {
                                        st.call_link_anchor =
                                            open.then_some(CallPopoverAnchor::Dock);
                                        cx.notify();
                                    });
                                })
                                .trigger(
                                    div()
                                        .id("voice-dock-goto")
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w(px(32.0))
                                                .h(px(32.0))
                                                .flex_shrink_0()
                                                .rounded(p.scaled_radius(rems(0.375)))
                                                .bg(qual_color.opacity(0.16))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    Icon::new(Lucide::Wifi)
                                                        .size(px(16.0))
                                                        .color(qual_color),
                                                ),
                                        )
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
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(qual_color)
                                                                .truncate()
                                                                .child("Voice Connected"),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded(p.scaled_radius(rems(0.25)))
                                                                .bg(p.sunken)
                                                                .border_1()
                                                                .border_color(p.line)
                                                                .flex_shrink_0()
                                                                .child(
                                                                    Text::metric(elapsed_text)
                                                                        .text_size(rems(10.5 / 16.0))
                                                                        .weight(FontWeight::MEDIUM)
                                                                        .color(p.muted),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(rems(11.0 / 16.0))
                                                        .text_color(p.muted)
                                                        .truncate()
                                                        .child(voice_state.name.clone()),
                                                ),
                                        ),
                                )
                                .content(link_card_content),
                        ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(icon_btn(
                                "voice-dock-noise",
                                Lucide::AudioLines,
                                "Voice & Noise Suppression Settings",
                                false,
                                Side::Top,
                                &p,
                                move |_, cx| {
                                    store_noise.update(cx, |st, cx| {
                                        st.open_settings(SettingsSection::Voice, cx);
                                    });
                                },
                            ))
                            .child(icon_btn(
                                "voice-dock-disconnect",
                                Lucide::PhoneOff,
                                "Disconnect",
                                false,
                                Side::Top,
                                &p,
                                move |_, cx| {
                                    store_leave.update(cx, |st, cx| {
                                        st.dispatch(Action::Voice(voice::Command::Leave), cx);
                                    });
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(pill_btn(
                        "voice-dock-cam",
                        if cam_on {
                            Lucide::Video
                        } else {
                            Lucide::VideoOff
                        },
                        if cam_on {
                            "Turn Off Camera".into()
                        } else {
                            "Turn On Camera".into()
                        },
                        cam_on,
                        &p,
                        Box::new(move |_, cx| {
                            store_cam.update(cx, |st, cx| {
                                st.dispatch(Action::Voice(voice::Command::Video(!cam_on)), cx);
                            });
                        }),
                    ))
                    .child(share_btn_el)
                    .child(pill_btn(
                        "voice-dock-activities",
                        Lucide::Rocket,
                        "Start an Activity".into(),
                        activities_active,
                        &p,
                        Box::new(move |_, cx| {
                            store_act_btn.update(cx, |st, cx| {
                                st.open_activities_modal(voice_room_for_act.clone(), cx);
                            });
                        }),
                    ))
                    .child(pill_btn(
                        "voice-dock-invite",
                        Lucide::Link,
                        invite_copy_label(store.read(cx).layout.invite_link_style, &store.read(cx).layout.invite_link_custom).into(),
                        false,
                        &p,
                        Box::new(move |_, cx| {
                            if !voice_room_for_share.is_empty() {
                                store_share_voice.update(cx, |st, cx| {
                                    st.copy_cordn_invite(voice_room_for_share.clone(), true, cx);
                                });
                            }
                        }),
                    )),
            )
            .child(div().w_full().h(px(1.0)).bg(p.line))
            .into_any_element()
    });

    let dev_open = *dev_pop_open.read(cx);
    let meter_level = store.read(cx).meter_level;
    let mic_meter_running = store.read(cx).input_meter.is_some();
    let dev_pop_toggle = dev_pop_open.clone();
    let dev_btn_toggle = dev_pop_open.clone();
    let dev_ear_toggle = dev_pop_open.clone();
    let st_qmic_pop = store.clone();
    let st_qmic_chev = store.clone();
    let store_meter_arm = store.clone();
    let store_open_voice = store.clone();
    let store_ctx_acc = store.clone();
    let store_ctx_sec = store.clone();
    let npub_ctx_copy = own_npub.clone();

    let sidebar_el = div()
        .id("sidebar-shell")
        .relative()
        .when(in_compact_drawer, |d| d.flex_1().min_w_0())
        .when(!in_compact_drawer, |d| d.w(px(width_px)).flex_shrink_0())
        .h_full()
        .bg(p.sidebar)
        .rounded_tl(p.scaled_radius(rems(0.75)))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(top_bar)
        .child({
            let st_filter = store.clone();
            let st_filter_clear = store.clone();
            div()
                .w_full()
                .px_2p5()
                .pt_2()
                .pb_1()
                .child(
                    SearchInput::new("sidebar-room-filter")
                        .state(&sidebar_filter_input)
                        .with_control_size(ControlSize::Sm)
                        .placeholder(match &nav {
                            Navigation::DirectMessages => "Filter direct messages...",
                            Navigation::Server(_) => "Filter channels...",
                        })
                        .clearable(true)
                        .on_change(move |_, _, cx| {
                            st_filter.update(cx, |_, cx| cx.notify());
                        })
                        .on_clear(move |_, cx| {
                            st_filter_clear.update(cx, |_, cx| cx.notify());
                        }),
                )
        })
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("sidebar-scroll-vp", &scroll_state).child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .pb_2()
                            .children(list_items),
                    ),
                ),
        )
        .into_any_element();

    let account_trigger = if sidebar_open {
        div()
            .id("account-card-copy-wrap")
            .w_full()
            .min_w_0()
            .child(
                Pressable::new("account-card-copy")
                    .role(Role::Button)
                    .aria_label(own_name.clone())
                    .w_full()
                    .min_w_0()
                    .px_1p5()
                    .py_1()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_click(move |_, _, cx| {
                        if !npub_for_copy.is_empty() {
                            copy_with_toast("npub", npub_for_copy.clone(), cx);
                        } else {
                            store_copy_npub.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::Account, cx);
                            });
                        }
                    })
                    .child(render_avatar(
                        own_avatar_img,
                        &own_name,
                        34.0,
                        None,
                        Some(Presence::Online),
                        p.panel,
                        &p,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(rems(13.0 / 16.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .truncate()
                                    .child(own_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(rems(11.0 / 16.0))
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(own_status.clone()),
                            ),
                    ),
            )
    } else {
        div()
            .id("account-card-copy-wrap")
            .child(
                Pressable::new("account-card-copy")
                    .role(Role::Button)
                    .aria_label(own_name.clone())
                    .p_1()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, cx| {
                        if !npub_for_copy.is_empty() {
                            copy_with_toast("npub", npub_for_copy.clone(), cx);
                        } else {
                            store_copy_npub.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::Account, cx);
                            });
                        }
                    })
                    .child(render_avatar(
                        own_avatar_img,
                        &own_name,
                        34.0,
                        None,
                        Some(Presence::Online),
                        p.panel,
                        &p,
                    )),
            )
    };

    let account_with_tip = attach_tooltip(
        account_trigger,
        "account-card-tip",
        if sidebar_open {
            SharedString::from("Click to copy npub1 · Right-click for identity & settings")
        } else {
            SharedString::from(format!(
                "{own_name} ({own_status}) · Click to copy npub1"
            ))
        },
    );

    let mut account_ctx = ContextMenu::new("account-card-ctx")
        .full_width(sidebar_open)
        .trigger(account_with_tip);
    if !npub_ctx_copy.is_empty() {
        account_ctx = account_ctx.item(
            DropdownMenuItem::new("Copy npub1 Identity")
                .icon(Lucide::Copy)
                .on_click(move |_, cx| {
                    copy_with_toast("npub", npub_ctx_copy.clone(), cx);
                }),
        );
    }
    account_ctx = account_ctx
        .item(
            DropdownMenuItem::new("Security & Invite QR")
                .icon(Lucide::Shield)
                .on_click(move |_, cx| {
                    store_ctx_sec.update(cx, |st, cx| {
                        st.open_security_modal(cx);
                    });
                }),
        )
        .item(
            DropdownMenuItem::new("Account & Identity Settings")
                .icon(Lucide::User)
                .on_click(move |_, cx| {
                    store_ctx_acc.update(cx, |st, cx| {
                        st.open_settings(SettingsSection::Account, cx);
                    });
                }),
        );

    // Sign-out is an account action, so it sits with the rest of them —
    // preview exits directly, a real account confirms first.
    {
        let preview_mode = store.read(cx).app.state.preview;
        let st_logout = store.clone();
        account_ctx = account_ctx.item(
            DropdownMenuItem::new(if preview_mode {
                "Exit Preview"
            } else {
                "Sign Out"
            })
            .icon(Lucide::LogOut)
            .on_click(move |_, cx| {
                st_logout.update(cx, |st, cx| {
                    if st.app.state.preview {
                        st.dispatch(Action::Logout, cx);
                    } else {
                        st.confirm_sign_out = true;
                        cx.notify();
                    }
                });
            }),
        );
    }

    // The other identities saved on this device switch in place — a park,
    // not a sign-out — then the picker for a new or imported one.
    #[cfg(feature = "cordn")]
    {
        let (can_switch, switchable) = {
            let s = store.read(cx);
            (
                s.app.state.account.is_some() && !s.app.state.preview,
                s.switchable_accounts(),
            )
        };
        if can_switch {
            for account in switchable {
                let label = account
                    .name
                    .clone()
                    .unwrap_or_else(|| account.short_npub.clone());
                let pk = account.pubkey.clone();
                let st_switch = store.clone();
                account_ctx = account_ctx.item(
                    DropdownMenuItem::new(format!("Switch to {label}"))
                        .icon(Lucide::Users)
                        .on_click(move |_, cx| {
                            st_switch.update(cx, |st, cx| {
                                st.request_switch_account(Some(pk.clone()), cx);
                            });
                        }),
                );
            }
            let st_switch_picker = store.clone();
            account_ctx = account_ctx.item(
                DropdownMenuItem::new("Switch / Add Identity…")
                    .icon(Lucide::UserPlus)
                    .on_click(move |_, cx| {
                        st_switch_picker.update(cx, |st, cx| {
                            st.request_switch_account(None, cx);
                        });
                    }),
            );
        }
    }

    let quick_dev_trigger = if sidebar_open {
        attach_tooltip(
            div()
                .id("account-dev-trigger")
                .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 22.0 } else { 16.0 }))
                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 28.0 }))
                .rounded_tr(p.scaled_radius(rems(0.375))).rounded_br(p.scaled_radius(rems(0.375)))
                .flex()
                .items_center()
                .justify_center()
                .bg(if dev_open {
                    p.active
                } else {
                    gpui::transparent_black()
                })
                .hover(move |st| st.bg(p.hover))
                .child(Icon::new(Lucide::ChevronDown).size(px(11.0)).color(p.muted)),
            "tip-account-dev-trigger",
            "Quick Audio Devices",
        )
        .into_any_element()
    } else {
        attach_tooltip(
            div()
                .id("account-dev-trigger")
                .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 28.0 }))
                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 28.0 }))
                .rounded(p.scaled_radius(rems(0.375)))
                .flex()
                .items_center()
                .justify_center()
                .bg(if dev_open {
                    p.active
                } else {
                    gpui::transparent_black()
                })
                .hover(move |st| st.bg(p.hover))
                .child(
                    Icon::new(Lucide::SlidersHorizontal)
                        .size(px(15.0))
                        .color(if dev_open { p.accent } else { p.secondary }),
                ),
            "tip-account-dev-trigger",
            "Quick Audio Devices",
        )
        .into_any_element()
    };

    let quick_dev_popover = Popover::new("account-quick-dev-pop")
        .open(dev_open)
        .side(if sidebar_open { Side::Top } else { Side::Right })
        .align(Align::End)
        .width(px(280.0))
        .on_open_change(move |open, _, cx| {
            dev_pop_toggle.update(cx, |b, _| *b = open);
            st_qmic_pop.update(cx, |st, cx| st.set_quick_mic_open(open, cx));
        })
        .trigger(quick_dev_trigger)
        .content(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .child("Quick Audio Devices"),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(rems(11.0 / 16.0))
                                .text_color(p.muted)
                                .child("Input Device"),
                        )
                        .child(mic_sel)
                        .child(if cfg!(any(target_os = "android", target_os = "ios")) && !mic_meter_running {
                            // Android shows the system mic indicator for any
                            // capture, so the meter waits for an explicit tap
                            // rather than starting on popover open.
                            Pressable::new("quick-mic-meter-start")
                                .role(Role::Button)
                                .aria_label("Test Microphone")
                                .px_1()
                                .py_0p5()
                                .rounded(p.scaled_radius(rems(0.25)))
                                .text_xs()
                                .text_color(p.link)
                                .on_click(move |_, _, cx| {
                                    store_meter_arm.update(cx, |st, cx| {
                                        st.arm_quick_mic_meter(cx);
                                    });
                                })
                                .child("Test Microphone")
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .pt_0p5()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .children((0..24).map(|seg_ix| {
                                    let threshold = (seg_ix as f32 + 1.0) / 24.0;
                                    let lit = meter_level >= threshold;
                                    let col = if !lit {
                                        p.sunken
                                    } else if seg_ix >= 20 {
                                        p.danger
                                    } else if seg_ix >= 15 {
                                        p.loud
                                    } else {
                                        p.live
                                    };
                                    div().flex_1().h(px(4.0)).rounded(p.scaled_radius(rems(0.25))).bg(col)
                                }))
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(rems(11.0 / 16.0))
                                .text_color(p.muted)
                                .child("Output Device"),
                        )
                        .child(spk_sel),
                )
                .child(
                    Pressable::new("quick-open-voice-settings")
                        .role(Role::Button)
                        .aria_label("Open Voice & Video Settings")
                        .px_1()
                        .py_0p5()
                        .rounded(p.scaled_radius(rems(0.25)))
                        .text_xs()
                        .text_color(p.link)
                        .on_click(move |_, _, cx| {
                            store_open_voice.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::Voice, cx);
                            });
                        })
                        .child("Open Voice & Video Settings ->"),
                ),
        );

    let bottom_dock_el = if sidebar_open {
        div()
            .id("left-nav-bottom-dock")
            .w_full()
            .flex_shrink_0()
            .px_2()
            .pb_2()
            .pt_1()
            .bg(p.rail)
            .child(
                div()
                    .w_full()
                    .rounded(p.scaled_radius(rems(0.5)))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.edge)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(voice_dock)
                    .child(
                        div()
                            .w_full()
                            .h(px(52.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(div().flex_1().min_w_0().overflow_hidden().child(account_ctx))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    // Mic + Chevron group (matching reference screenshot)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .rounded(p.scaled_radius(rems(0.375)))
                                            .bg(if shown_muted {
                                                p.danger.opacity(0.14)
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .child(icon_btn(
                                                "account-mute",
                                                if shown_muted {
                                                    Lucide::MicOff
                                                } else {
                                                    Lucide::Mic
                                                },
                                                mute_tooltip,
                                                shown_muted,
                                                Side::Top,
                                                &p,
                                                move |_, cx| {
                                                    store_mute.update(cx, |st, cx| {
                                                        st.toggle_mute_control(cx);
                                                    });
                                                },
                                            ))
                                            .child(attach_tooltip(
                                                div()
                                                    .id("account-mic-chevron")
                                                    .w(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                                                        22.0
                                                    } else {
                                                        15.0
                                                    }))
                                                    .h(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                                                        36.0
                                                    } else {
                                                        28.0
                                                    }))
                                                    .rounded_tr(p.scaled_radius(rems(0.375))).rounded_br(p.scaled_radius(rems(0.375)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(move |st| st.bg(p.hover))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        move |_, window, cx| {
                                                            window.prevent_default();
                                                            cx.stop_propagation();
                                                            let mut next = false;
                                                            dev_btn_toggle.update(cx, |b, _| {
                                                                *b = !*b;
                                                                next = *b;
                                                            });
                                                            st_qmic_chev.update(cx, |st, cx| {
                                                                st.set_quick_mic_open(next, cx);
                                                            });
                                                        },
                                                    )
                                                    .child(
                                                        Icon::new(Lucide::ChevronDown)
                                                            .size(px(11.0))
                                                            .color(p.muted),
                                                    ),
                                                "tip-account-mic-chevron",
                                                "Input Device Options",
                                            )),
                                    )
                                    // Headphones + Chevron group (matching reference screenshot)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .rounded(p.scaled_radius(rems(0.375)))
                                            .bg(if shown_deafened {
                                                p.danger.opacity(0.14)
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .child(icon_btn(
                                                "account-deafen",
                                                Lucide::Headphones,
                                                deafen_tooltip,
                                                shown_deafened,
                                                Side::Top,
                                                &p,
                                                move |_, cx| {
                                                    let _ = &dev_ear_toggle;
                                                    store_deaf.update(cx, |st, cx| {
                                                        st.toggle_deafen_control(cx);
                                                    });
                                                },
                                            ))
                                            .child(quick_dev_popover),
                                    )
                                    .child(icon_btn(
                                        "account-settings-btn",
                                        Lucide::Settings,
                                        "User Settings",
                                        false,
                                        Side::Top,
                                        &p,
                                        move |_, cx| {
                                            store_settings.update(cx, |st, cx| {
                                                st.open_settings(SettingsSection::Account, cx);
                                            });
                                        },
                                    ))
                                    .child(icon_btn(
                                        "account-logout-btn",
                                        Lucide::LogOut,
                                        if preview_mode {
                                            "Exit Preview"
                                        } else {
                                            "Sign Out"
                                        },
                                        false,
                                        Side::Top,
                                        &p,
                                        move |_, cx| {
                                            store_logout.update(cx, |st, cx| {
                                                if st.app.state.preview {
                                                    st.dispatch(Action::Logout, cx);
                                                } else {
                                                    st.confirm_sign_out = true;
                                                    cx.notify();
                                                }
                                            });
                                        },
                                    )),
                            ),
                    ),
            )
            .into_any_element()
    } else {
        // Collapsed into the 72px orb rail: vertical stack of profile & audio controls
        let collapsed_voice = voice_state.active().then(|| {
            let store_go_col = store.clone();
            let store_leave_col = store.clone();
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(icon_btn(
                    "voice-dock-goto-collapsed",
                    Lucide::Wifi,
                    "Voice Connected · Click to Open Call",
                    true,
                    Side::Right,
                    &p,
                    move |_, cx| {
                        store_go_col.update(cx, |st, cx| {
                            st.dispatch(Action::GoToCall, cx);
                        });
                    },
                ))
                .child(icon_btn(
                    "voice-dock-disconnect-collapsed",
                    Lucide::PhoneOff,
                    "Disconnect Voice",
                    false,
                    Side::Right,
                    &p,
                    move |_, cx| {
                        store_leave_col.update(cx, |st, cx| {
                            st.dispatch(Action::Voice(voice::Command::Leave), cx);
                        });
                    },
                ))
                .child(div().w(px(32.0)).h(px(1.0)).bg(p.line))
                .into_any_element()
        });

        div()
            .id("left-nav-bottom-dock")
            .w_full()
            .flex_shrink_0()
            .px_1p5()
            .pb_2()
            .pt_1()
            .bg(p.rail)
            .child(
                div()
                    .w_full()
                    .py_1p5()
                    .rounded(p.scaled_radius(rems(0.5)))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.edge)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .children(collapsed_voice)
                    .child(icon_btn(
                        "account-mute",
                        if shown_muted {
                            Lucide::MicOff
                        } else {
                            Lucide::Mic
                        },
                        mute_tooltip,
                        shown_muted,
                        Side::Right,
                        &p,
                        move |_, cx| {
                            store_mute.update(cx, |st, cx| {
                                st.toggle_mute_control(cx);
                            });
                        },
                    ))
                    .child(icon_btn(
                        "account-deafen",
                        Lucide::Headphones,
                        deafen_tooltip,
                        shown_deafened,
                        Side::Right,
                        &p,
                        move |_, cx| {
                            let _ = (&dev_btn_toggle, &dev_ear_toggle);
                            store_deaf.update(cx, |st, cx| {
                                st.toggle_deafen_control(cx);
                            });
                        },
                    ))
                    .child(quick_dev_popover)
                    .child(icon_btn(
                        "account-settings-btn",
                        Lucide::Settings,
                        "User Settings (Ctrl+,)",
                        false,
                        Side::Right,
                        &p,
                        move |_, cx| {
                            store_settings.update(cx, |st, cx| {
                                st.open_settings(SettingsSection::Account, cx);
                            });
                        },
                    ))
                    .child(icon_btn(
                        "account-logout-btn-collapsed",
                        Lucide::LogOut,
                        if preview_mode {
                            "Exit Preview"
                        } else {
                            "Sign Out"
                        },
                        false,
                        Side::Right,
                        &p,
                        move |_, cx| {
                            store_logout_col.update(cx, |st, cx| {
                                if st.app.state.preview {
                                    st.dispatch(Action::Logout, cx);
                                } else {
                                    st.confirm_sign_out = true;
                                    cx.notify();
                                }
                            });
                        },
                    ))
                    .child(div().w(px(32.0)).h(px(1.0)).bg(p.line))
                    .child(account_ctx),
            )
            .into_any_element()
    };

    (sidebar_el, bottom_dock_el)
}

/// The heading of a folder in a list of channels: folds its channels away,
/// and its menu renames, moves and deletes it. `sid` keeps whether it is
/// folded; a folder made from its menu is made from `place`.
#[allow(clippy::too_many_arguments)]
fn render_category_header(
    store: &Entity<HushroomStore>,
    sid: &str,
    place: &str,
    cix: usize,
    count: usize,
    cat: &hushroom_core::application::ListedCategory,
    p: &HushroomPalette,
    cx: &App,
) -> (gpui::AnyElement, bool) {
    let sid = sid.to_owned();
    let place = place.to_owned();
    let collapsed = store.read(cx).is_channel_collapsed(&sid, &cat.name);
    let store_cat = store.clone();
    let sid_cat = sid.clone();
    let cname = cat.name.clone();
    let hdr_row = Pressable::new(SharedString::from(format!("cat-hdr-{cix}")))
        .role(Role::Button)
        .aria_label(cat.name.clone())
        .open(!collapsed)
        .w_full()
        .px_3()
        .pt_2p5()
        .pb_1()
        .flex()
        .items_center()
        .gap_1()
        .on_click(move |_, _, cx| {
            store_cat.update(cx, |st, cx| {
                st.toggle_category_collapsed(&sid_cat, &cname, cx);
            });
        })
        .child(
            Icon::new(if collapsed {
                Lucide::ChevronRight
            } else {
                Lucide::ChevronDown
            })
            .size(px(12.0))
            .color(p.muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(rems(11.0 / 16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .truncate()
                .child(cat.name.to_uppercase()),
        );
    let hdr_el = if let Some(fid) = cat.id.strip_prefix("staircase:folder:").map(str::to_owned) {
        let has_cat_unread = !store.read(cx).app.unread_in_category(&cat.id).is_empty();
        let cat_id_mark = cat.id.clone();
        let cat_id_edit = cat.id.clone();
        let st_mark = store.clone();
        let st_new_c = store.clone();
        let sid_new_c = place.clone();
        let st_ren = store.clone();
        let st_up = store.clone();
        let st_dn = store.clone();
        let st_del = store.clone();
        let fid_up = fid.clone();
        let fid_dn = fid.clone();
        let fid_del = fid.clone();
        let mut cmenu = ContextMenu::new(SharedString::from(format!("cat-ctx-{cix}")))
            .full_width(true)
            .trigger(hdr_row);
        if has_cat_unread {
            cmenu = cmenu
                .item(
                    DropdownMenuItem::new("Mark Category Read")
                        .icon(Lucide::CheckCheck)
                        .on_click(move |_, cx| {
                            st_mark.update(cx, |st, cx| {
                                st.dispatch(
                                    Action::MarkRead(cat_id_mark.clone()),
                                    cx,
                                );
                            });
                        }),
                )
                .separator();
        }
        let mut cmenu = cmenu
            .item(
                DropdownMenuItem::new("Rename Category")
                    .icon(Lucide::Pencil)
                    .on_click(move |_, cx| {
                        st_ren.update(cx, |st, cx| {
                            st.open_edit_or_overview_for_room(&cat_id_edit, cx);
                        });
                    }),
            )
            .item(
                DropdownMenuItem::new("Create Category")
                    .icon(Lucide::FolderPlus)
                    .on_click(move |_, cx| {
                        st_new_c.update(cx, |st, cx| {
                            st.dispatch(
                                Action::NewChannel {
                                    place: sid_new_c.clone(),
                                    kind: chat::ChannelKind::Category,
                                },
                                cx,
                            );
                        });
                    }),
            );
        if cix > 0 {
            cmenu = cmenu.item(
                DropdownMenuItem::new("Move Category Up")
                    .icon(Lucide::ArrowUp)
                    .on_click(move |_, cx| {
                        st_up.update(cx, |st, cx| {
                            if let Some(snap) = st.app.state.cordn.as_ref() {
                                let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
                                let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                let mut order: Vec<String> = snap
                                    .folders
                                    .live_folders()
                                    .into_iter()
                                    .map(|f| f.id.clone())
                                    .collect();
                                if let Some(pos) = order.iter().position(|id| id == &fid_up)
                                    && pos > 0
                                {
                                    order.swap(pos, pos - 1);
                                    let next = snap.folders.reorder(&order, stamp, by);
                                    st.cordn_cmd(
                                        CordnCommand::SaveFolders { folders: next },
                                        cx,
                                    );
                                }
                            }
                        });
                    }),
            );
        }
        if cix + 1 < count {
            cmenu = cmenu.item(
                DropdownMenuItem::new("Move Category Down")
                    .icon(Lucide::ArrowDown)
                    .on_click(move |_, cx| {
                        st_dn.update(cx, |st, cx| {
                            if let Some(snap) = st.app.state.cordn.as_ref() {
                                let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
                                let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                let mut order: Vec<String> = snap
                                    .folders
                                    .live_folders()
                                    .into_iter()
                                    .map(|f| f.id.clone())
                                    .collect();
                                if let Some(pos) = order.iter().position(|id| id == &fid_dn)
                                    && pos + 1 < order.len()
                                {
                                    order.swap(pos, pos + 1);
                                    let next = snap.folders.reorder(&order, stamp, by);
                                    st.cordn_cmd(
                                        CordnCommand::SaveFolders { folders: next },
                                        cx,
                                    );
                                }
                            }
                        });
                    }),
            );
        }
        cmenu
            .separator()
            .item(
                DropdownMenuItem::new("Delete Category")
                    .icon(Lucide::Trash2)
                    .destructive(true)
                    .on_click(move |_, cx| {
                        st_del.update(cx, |st, cx| {
                            if let Some(snap) = st.app.state.cordn.as_ref() {
                                let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
                                let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                let next = snap.folders.delete_folder(&fid_del, stamp, by);
                                st.cordn_cmd(
                                    CordnCommand::SaveFolders { folders: next },
                                    cx,
                                );
                            }
                        });
                    }),
            )
            .into_any_element()
    } else {
        hdr_row.into_any_element()
    };
    // In the folder sections a folder's heading is dragged onto another's
    // to put it there.
    let hdr_el = match cat.id.strip_prefix("staircase:folder:") {
        Some(fid) if sid == chat_list::SECTIONS_KEY => {
            chat_list::draggable_folder(store, fid, &cat.name, cix, hdr_el, p)
        }
        _ => hdr_el,
    };
    (hdr_el, collapsed)
}

/// How tall a row of the folder rail's list is, and how large its picture.
const TALL_ROW: f32 = 56.0;
const TALL_PICTURE: f32 = 40.0;

/// A row's name, with its chat's newest message under it in a tall row.
fn with_last_message(
    tall: bool,
    last_message: Option<std::sync::Arc<str>>,
    p: &HushroomPalette,
    name: gpui::Div,
) -> gpui::AnyElement {
    if !tall {
        return name.into_any_element();
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(name.w_full().flex_none())
        .when_some(last_message, |d, line| {
            d.child(
                div()
                    .w_full()
                    .text_size(rems(12.0 / 16.0))
                    .text_color(p.muted)
                    .truncate()
                    .child(SharedString::from(line)),
            )
        })
        .into_any_element()
}

/// The folder sections' rows: direct messages, then each folder's groups,
/// then the groups in none, each under a heading that folds them away.
#[allow(clippy::too_many_arguments)]
fn render_section_items(
    store: &Entity<HushroomStore>,
    list_items: &mut Vec<gpui::AnyElement>,
    rooms: &[ChatRoom],
    categories: &[hushroom_core::application::ListedCategory],
    place: Option<&str>,
    selected: Option<&str>,
    pinned: &[String],
    pictures: &std::collections::HashMap<String, std::sync::Arc<chat::Picture>>,
    voice_state: &voice::State,
    p: &HushroomPalette,
    cx: &App,
) {
    let dms: Vec<&ChatRoom> = rooms.iter().filter(|room| room.direct).collect();
    if !dms.is_empty() {
        let (header, collapsed) = chat_list::render_section_header(
            store,
            chat_list::DMS_SECTION,
            "Direct Messages",
            chat_list::unread_of(dms.iter().copied()),
            p,
            cx,
        );
        list_items.push(header);
        if !collapsed {
            for (ix, room) in dms.iter().enumerate() {
                let active = selected == Some(room.id.as_str());
                let is_pinned = pinned.contains(&room.id);
                list_items.push(render_dm_row(
                    store, ix, room, active, is_pinned, false, pictures, p, cx,
                ));
            }
        }
    }
    let mut ix = 0;
    let mut channel_row = |room: &ChatRoom, list_items: &mut Vec<gpui::AnyElement>| {
        let active = selected == Some(room.id.as_str());
        list_items.push(render_channel_row(
            store, ix, room, active, false, false, voice_state, p, cx,
        ));
        ix += 1;
    };
    for (cix, cat) in categories.iter().enumerate() {
        let (header, collapsed) = render_category_header(
            store,
            chat_list::SECTIONS_KEY,
            place.unwrap_or(chat_list::SECTIONS_KEY),
            cix,
            categories.len(),
            cat,
            p,
            cx,
        );
        list_items.push(header);
        if !collapsed {
            for room in rooms
                .iter()
                .filter(|room| !room.direct && room.category_id.as_deref() == Some(cat.id.as_str()))
            {
                channel_row(room, list_items);
            }
        }
    }
    let loose: Vec<&ChatRoom> = rooms
        .iter()
        .filter(|room| {
            !room.direct
                && !categories
                    .iter()
                    .any(|cat| room.category_id.as_deref() == Some(cat.id.as_str()))
        })
        .collect();
    if !loose.is_empty() {
        let (header, collapsed) = chat_list::render_section_header(
            store,
            chat_list::GROUPS_SECTION,
            "Groups",
            chat_list::unread_of(loose.iter().copied()),
            p,
            cx,
        );
        list_items.push(header);
        if !collapsed {
            for room in loose {
                channel_row(room, list_items);
            }
        }
    }
    if rooms.is_empty() {
        list_items.push(
            div()
                .w_full()
                .p_2p5()
                .child(
                    EmptyState::new("No Chats")
                        .icon(Lucide::MessageSquare)
                        .description("Direct messages and groups appear here, each group under its folder."),
                )
                .into_any_element(),
        );
    }
}

/// Where the menu of `rid`'s sidebar row is open, if it is.
fn row_menu_at(
    store: &Entity<HushroomStore>,
    rid: &str,
    cx: &App,
) -> Option<gpui::Point<gpui::Pixels>> {
    store
        .read(cx)
        .room_row_menu
        .as_ref()
        .filter(|(r, _)| r == rid)
        .map(|(_, at)| *at)
}

/// Hands a row's menu to the store, so that a right-click and the row's ⋮
/// button open the one menu.
fn control_row_menu(
    menu: ContextMenu,
    store: &Entity<HushroomStore>,
    rid: &str,
    at: Option<gpui::Point<gpui::Pixels>>,
) -> ContextMenu {
    let store = store.clone();
    let rid = rid.to_owned();
    menu.open(at.is_some())
        .position(at.unwrap_or_else(|| gpui::point(px(0.0), px(0.0))))
        .on_open_change(move |open, at, _, cx| {
            store.update(cx, |st, cx| {
                if open {
                    st.room_row_menu = Some((rid.clone(), at));
                } else if st.room_row_menu.as_ref().is_some_and(|(r, _)| *r == rid) {
                    st.room_row_menu = None;
                } else {
                    return;
                }
                cx.notify();
            });
        })
}

/// The ⋮ button of a sidebar row: opens the row's menu under the button.
fn row_menu_button(
    store: &Entity<HushroomStore>,
    btn_id: SharedString,
    rid: &str,
    hover_bg: gpui::Hsla,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default()));
    let bounds_prepaint = bounds.clone();
    // The menu closes on any press outside it, this button's too, before the
    // button hears the press: note whether it was open, so that a second
    // press closes the menu instead of opening it again.
    let was_open = std::rc::Rc::new(std::cell::Cell::new(false));
    let was_open_cap = was_open.clone();
    let store_cap = store.clone();
    let store_open = store.clone();
    let rid_cap = rid.to_owned();
    let rid_open = rid.to_owned();
    let tip_id = SharedString::from(format!("tip-{btn_id}"));
    attach_tooltip(
        div()
            .id(btn_id)
            .relative()
            .w(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                TOUCH_ICON_BTN_PX - 8.0
            } else {
                22.0
            }))
            .h(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                TOUCH_ICON_BTN_PX - 8.0
            } else {
                22.0
            }))
            .rounded(p.scaled_radius(rems(0.25)))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |st| st.bg(hover_bg))
            .capture_any_mouse_down(move |_, _, cx| {
                was_open_cap.set(row_menu_at(&store_cap, &rid_cap, cx).is_some());
            })
            .on_mouse_down(MouseButton::Left, move |ev, win, cx| {
                win.prevent_default();
                cx.stop_propagation();
                if was_open.get() {
                    return;
                }
                let b = bounds.get();
                let at = if b.size.width > px(0.0) {
                    b.bottom_left()
                } else {
                    ev.position
                };
                store_open.update(cx, |st, cx| {
                    st.room_row_menu = Some((rid_open.clone(), at));
                    cx.notify();
                });
            })
            .child(
                gpui::canvas(move |b, _, _| bounds_prepaint.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(Icon::new(Lucide::EllipsisVertical).size(px(if cfg!(any(target_os = "android", target_os = "ios")) { 16.0 } else { 13.5 })).color(p.secondary)),
        tip_id,
        "More",
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_dm_row(
    store: &Entity<HushroomStore>,
    ix: usize,
    room: &ChatRoom,
    active: bool,
    is_pinned: bool,
    tall: bool,
    pictures: &std::collections::HashMap<String, std::sync::Arc<chat::Picture>>,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let rid = room.id.clone();
    let rname = room.name.clone();
    let unread = if room.unread_badge() { room.unread } else { 0 };
    let mentions = if room.mention_badge() { room.mentions } else { 0 };
    let muted = room.muted;
    let mute_tip = mute_hint(room.muted, room.muted_until, &chrono::Local::now());
    let presence = room.presence;
    let last_message = room.last_message.clone();
    let avatar_img = room
        .avatar
        .as_deref()
        .and_then(|u| store.read(cx).images.get_or_queue(u, pictures));

    let store_sel = store.clone();
    let store_close = store.clone();
    let store_pin = store.clone();
    let store_read = store.clone();
    let store_mute = store.clone();
    let store_inv = store.clone();
    let store_link = store.clone();
    let store_leave = store.clone();

    let rid_sel = rid.clone();
    let rid_close = rid.clone();
    let rid_pin = rid.clone();
    let rid_read = rid.clone();
    let rid_mute = rid.clone();
    let rid_inv = rid.clone();
    let rid_link = rid.clone();
    // the id as Cordn knows it, without the app's own `staircase:` key prefix
    let rid_copy = hushroom_core::application::network_id(&rid).to_owned();
    let rid_leave = rid.clone();
    let p_hover = p.hover;
    let group_id = SharedString::from(format!("dm-row-grp-{ix}"));
    let menu_at = row_menu_at(store, &rid, cx);

    let row = div()
        .id(SharedString::from(format!("dm-row-wrap-{ix}")))
        .group(group_id.clone())
        .relative()
        .min_w_0()
        .mx_2()
        .my(px(1.0))
        .child(
            Pressable::new(SharedString::from(format!("dm-row-{ix}")))
                .role(Role::Button)
                .aria_label(rname.clone())
                .selected(active)
                .state_style(StateStyle::new().selected(|s| s.bg(p.active)))
                .relative()
                .w_full()
                .min_w_0()
                .px_2()
                .min_h(px(if tall { TALL_ROW } else { 36.0 }))
                .rounded(p.scaled_radius(rems(0.375)))
                .flex()
                .items_center()
                .gap_2()
                .bg(if active {
                    p.active
                } else {
                    gpui::transparent_black()
                })
                .on_click(move |_, _, cx| {
                    store_sel.update(cx, |st, cx| {
                        st.mobile_drawer_open = false;
                        st.dispatch(Action::SelectRoom(rid_sel.clone()), cx);
                    });
                })
                .when(active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .w(px(3.0))
                            .h(px(18.0))
                            .rounded_r_full()
                            .bg(p.accent),
                    )
                })
                .when(!active && (mentions > 0 || unread > 0), |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .w(px(3.0))
                            .h(px(8.0))
                            .rounded_r_full()
                            .bg(p.text),
                    )
                })
                .child(render_avatar(
                    avatar_img,
                    &rname,
                    if tall { TALL_PICTURE } else { 26.0 },
                    None,
                    presence,
                    p.sidebar,
                    p,
                ))
                .child(with_last_message(tall, last_message.clone(), p,
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .text_size(rems(13.0 / 16.0))
                                .font_weight(if active || unread > 0 || mentions > 0 {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active || unread > 0 || mentions > 0 {
                                    p.text
                                } else if muted {
                                    p.faint
                                } else {
                                    p.secondary
                                })
                                .truncate()
                                .child(rname),
                        )
                        .when(is_pinned, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .child(Icon::new(Lucide::Pin).size(px(11.0)).color(p.accent)),
                            )
                        })
                        .when(muted, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .child(
                                        Icon::new(Lucide::BellOff).size(px(11.0)).color(p.faint),
                                    ),
                            )
                        }),
                ))
                .when(mentions > 0 || unread > 0, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .group_hover(group_id.clone(), |st| st.invisible())
                            .child(unread_pill(
                                if mentions > 0 { mentions } else { unread },
                                mentions > 0,
                                p,
                            )),
                    )
                }),
        )
        .child(
            div()
                .absolute()
                .right(px(4.0))
                .top(px(5.0))
                .bottom(px(5.0))
                .px_0p5()
                .rounded(p.scaled_radius(rems(0.25)))
                .bg(if active { p.active } else { p_hover })
                .flex()
                .items_center()
                .gap_0p5()
                .when(menu_at.is_none(), |d| {
                    d.invisible().group_hover(group_id, |st| st.visible())
                })
                .child(
                    div()
                        .id(SharedString::from(format!("dm-close-{ix}")))
                        .w(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                            TOUCH_ICON_BTN_PX - 8.0
                        } else {
                            22.0
                        }))
                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) {
                            TOUCH_ICON_BTN_PX - 8.0
                        } else {
                            22.0
                        }))
                        .rounded(p.scaled_radius(rems(0.25)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |st| st.bg(p.active))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            store_close.update(cx, |st, cx| {
                                st.dispatch(Action::AskLeaveGroup(rid_close.clone()), cx);
                            });
                        })
                        .child(Icon::new(Lucide::X).size(px(12.0)).color(p.muted)),
                )
                .child(row_menu_button(
                    store,
                    SharedString::from(format!("dm-more-{ix}")),
                    &rid,
                    p.active,
                    p,
                )),
        );

    let row = attach_tooltip(row, SharedString::from(format!("dm-mute-tip-{ix}")), mute_tip);
    let mut ctx = control_row_menu(
        ContextMenu::new(SharedString::from(format!("dm-ctx-{ix}"))),
        store,
        &rid,
        menu_at,
    )
        .full_width(true)
        .trigger(row)
        .item(
            DropdownMenuItem::new(if is_pinned { "Unpin DM" } else { "Pin DM" })
                .icon(Lucide::Pin)
                .on_click(move |_, cx| {
                    store_pin.update(cx, |st, cx| {
                        st.dispatch(
                            Action::Pin {
                                room: rid_pin.clone(),
                                pinned: !is_pinned,
                            },
                            cx,
                        );
                    });
                }),
        )
        .item(
            DropdownMenuItem::new("Mark as Read")
                .icon(Lucide::Check)
                .on_click(move |_, cx| {
                    store_read.update(cx, |st, cx| {
                        st.dispatch(Action::MarkRead(rid_read.clone()), cx);
                    });
                }),
        );
    if room.network == hushroom_core::network::Network::Cordn {
        ctx = ctx.item(
            DropdownMenuItem::new(if muted {
                "Unmute Conversation"
            } else {
                "Mute Conversation"
            })
            .icon(if muted { Lucide::Bell } else { Lucide::BellOff })
            .on_click(move |_, cx| {
                store_mute.update(cx, |st, cx| {
                    if muted {
                        st.cordn_cmd(
                            CordnCommand::MuteChannel {
                                room: rid_mute.clone(),
                                muted: false,
                            },
                            cx,
                        );
                    } else {
                        st.mute_dialog_room = Some(rid_mute.clone());
                    }
                });
            }),
        );
    }
    // An admin of the DM renames it, as on cordn.net.
    if store
        .read(cx)
        .app
        .menu_choices(&rid)
        .contains(&hushroom_core::application::MenuChoice::EditChannel)
    {
        let store_rename = store.clone();
        let rid_rename = rid.clone();
        ctx = ctx.item(
            DropdownMenuItem::new("Rename")
                .icon(Lucide::Pencil)
                .on_click(move |_, cx| {
                    store_rename.update(cx, |st, cx| {
                        st.dispatch(
                            Action::AskChannel(hushroom_core::application::ChannelAsk::Edit(
                                rid_rename.clone(),
                            )),
                            cx,
                        );
                    });
                }),
        );
    }
    ctx.item(
        DropdownMenuItem::new("Invite Members")
            .icon(Lucide::UserPlus)
            .on_click(move |_, cx| {
                open_room_invite_popover(&store_inv, &rid_inv, cx);
            }),
    )
        .item(
            DropdownMenuItem::new(invite_copy_label(store.read(cx).layout.invite_link_style, &store.read(cx).layout.invite_link_custom))
                .icon(Lucide::Link)
                .on_click(move |_, cx| {
                    store_link.update(cx, |st, cx| {
                        st.copy_cordn_invite(rid_link.clone(), true, cx);
                    });
                }),
        )
        .item({
            let store_sec = store.clone();
            let rid_sec = rid.clone();
            DropdownMenuItem::new("Security & Invite QR")
                .icon(Lucide::Shield)
                .on_click(move |_, cx| {
                    store_sec.update(cx, |st, cx| {
                        if st.app.state.selected.as_deref() != Some(rid_sec.as_str()) {
                            st.dispatch(Action::SelectRoom(rid_sec.clone()), cx);
                        }
                        st.open_security_modal(cx);
                    });
                })
        })
        .item(
            DropdownMenuItem::new("Copy Room ID")
                .icon(Lucide::Copy)
                .on_click(move |_, cx| {
                    copy_with_toast("room id", rid_copy.clone(), cx);
                }),
        )
        .separator()
        .item(
            DropdownMenuItem::new("Leave Chat")
                .icon(Lucide::LogOut)
                .destructive(true)
                .on_click(move |_, cx| {
                    store_leave.update(cx, |st, cx| {
                        st.dispatch(Action::AskLeaveGroup(rid_leave.clone()), cx);
                    });
                }),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_channel_row(
    store: &Entity<HushroomStore>,
    ix: usize,
    room: &ChatRoom,
    active: bool,
    _is_admin: bool,
    tall: bool,
    voice_state: &voice::State,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let rid = room.id.clone();
    let rname = room.name.clone();
    let unread = if room.unread_badge() { room.unread } else { 0 };
    let mentions = if room.mention_badge() { room.mentions } else { 0 };
    let muted = room.muted;
    let mute_tip = mute_hint(room.muted, room.muted_until, &chrono::Local::now());
    let is_voice = room.voice;
    let last_message = room.last_message.clone();
    let in_this_voice = voice_state.room.as_deref() == Some(rid.as_str());
    let call_timer = store.read(cx).room_call_elapsed_text(&rid);
    let p_hover = p.hover;
    let group_id = SharedString::from(format!("ch-row-grp-{ix}"));
    let menu_at = row_menu_at(store, &rid, cx);
    // Read here, not passed in, so every list that draws a channel row
    // shows its pin.
    let (is_pinned, can_pin) = {
        let state = &store.read(cx).app.state;
        (state.pinned.contains(&rid), !state.preview)
    };

    let store_sel = store.clone();
    let store_chat = store.clone();
    let store_inv_h = store.clone();
    let store_edit_h = store.clone();
    let store_read = store.clone();
    let store_mute = store.clone();
    let store_leave = store.clone();

    let rid_sel = rid.clone();
    let rid_chat = rid.clone();
    let rid_inv_h = rid.clone();
    let rid_edit_h = rid.clone();
    let rid_read = rid.clone();
    let rid_mute = rid.clone();
    let rid_leave = rid.clone();

    let make_hover_btn = |btn_id: SharedString,
                          icon: Lucide,
                          tip: &'static str,
                          on_click: Box<dyn Fn(&mut Window, &mut App) + 'static>| {
        let tip_id = SharedString::from(format!("tip-{btn_id}"));
        let edge = if cfg!(any(target_os = "android", target_os = "ios")) {
            TOUCH_ICON_BTN_PX - 8.0
        } else {
            22.0
        };
        let glyph = if cfg!(any(target_os = "android", target_os = "ios")) { 16.0 } else { 13.5 };
        attach_tooltip(
            div()
                .id(btn_id)
                .w(px(edge))
                .h(px(edge))
                .rounded(p.scaled_radius(rems(0.25)))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |st| st.bg(p_hover))
                .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                    win.prevent_default();
                    cx.stop_propagation();
                    on_click(win, cx);
                })
                .child(Icon::new(icon).size(px(glyph)).color(p.secondary)),
            tip_id,
            tip,
        )
    };

    let mut hover_btns: Vec<gpui::AnyElement> = Vec::new();
    if is_voice {
        hover_btns.push(
            make_hover_btn(
                SharedString::from(format!("ch-h-chat-{ix}")),
                Lucide::MessageSquare,
                "Open Chat",
                Box::new(move |_, cx| {
                    store_chat.update(cx, |st, cx| {
                        st.mobile_drawer_open = false;
                        st.call_chat_open = true;
                        st.dispatch(Action::SelectRoom(rid_chat.clone()), cx);
                    });
                }),
            )
            .into_any_element(),
        );
    }
    hover_btns.push(
        make_hover_btn(
            SharedString::from(format!("ch-h-inv-{ix}")),
            Lucide::UserPlus,
            if is_voice {
                "Invite to Voice"
            } else {
                "Invite to Channel"
            },
            Box::new(move |_, cx| {
                store_inv_h.update(cx, |st, cx| {
                    if is_voice {
                        st.open_invite_for_room(&rid_inv_h, cx);
                    } else {
                        st.open_invite_link_for_room(&rid_inv_h, cx);
                    }
                });
            }),
        )
        .into_any_element(),
    );
    hover_btns.push(
        make_hover_btn(
            SharedString::from(format!("ch-h-edit-{ix}")),
            Lucide::Settings,
            "Edit Channel",
            Box::new(move |_, cx| {
                store_edit_h.update(cx, |st, cx| {
                    st.open_edit_or_overview_for_room(&rid_edit_h, cx);
                });
            }),
        )
        .into_any_element(),
    );
    hover_btns.push(row_menu_button(
        store,
        SharedString::from(format!("ch-h-more-{ix}")),
        &rid,
        p_hover,
        p,
    ));

    // A group with a picture or an emoji of its own shows that where the
    // others show a #.
    let own_mark = (!is_voice && !room.locked)
        .then(|| {
            let s = store.read(cx);
            let details = s
                .app
                .state
                .cordn
                .as_ref()
                .and_then(|sc| sc.room_details.get(&room.id));
            crate::ui::views::group_details::group_mark(s, details, &room.name, 16.0, p)
        })
        .flatten();
    let tall_mark = (tall && !room.locked && !is_voice)
        .then(|| {
            let s = store.read(cx);
            let details = s
                .app
                .state
                .cordn
                .as_ref()
                .and_then(|sc| sc.room_details.get(&room.id));
            crate::ui::views::group_details::group_mark(s, details, &room.name, TALL_PICTURE, p)
                .unwrap_or_else(|| render_avatar(None, &room.name, TALL_PICTURE, None, None, p.sidebar, p))
        });
    let icon_el: gpui::AnyElement = if let Some(mark) = tall_mark {
        mark
    } else if let Some(mark) = own_mark {
        mark
    } else if is_voice {
        Icon::new(Lucide::Volume2)
            .size(px(15.0))
            .color(if in_this_voice {
                p.live
            } else if active {
                p.text
            } else {
                p.muted
            })
            .into_any_element()
    } else if room.locked {
        svg()
            .path("hushroom/hash-lock.svg")
            .size(px(15.0))
            .text_color(if active { p.text } else { p.muted })
            .into_any_element()
    } else {
        svg()
            .path("hushroom/hash.svg")
            .size(px(15.0))
            .text_color(if active { p.text } else { p.muted })
            .into_any_element()
    };

    let show_live_fallback =
        call_timer.is_none() && (in_this_voice || (is_voice && !room.people.is_empty()));
    let has_trailing_idle = call_timer.is_some()
        || show_live_fallback
        || mentions > 0
        || unread > 0
        || muted
        || is_pinned;

    let row = div()
        .id(SharedString::from(format!("ch-row-wrap-{ix}")))
        .group(group_id.clone())
        .relative()
        .min_w_0()
        .mx_2()
        .my(px(1.0))
        .child(
            Pressable::new(SharedString::from(format!("ch-row-{ix}")))
                .role(Role::Button)
                .aria_label(rname.clone())
                .selected(active)
                .state_style(StateStyle::new().selected(|s| s.bg(p.active)))
                .relative()
                .w_full()
                .min_w_0()
                .px_2()
                .min_h(px(if tall { TALL_ROW } else { 32.0 }))
                .rounded(p.scaled_radius(rems(0.375)))
                .flex()
                .items_center()
                .gap_1p5()
                .bg(if active {
                    p.active
                } else {
                    gpui::transparent_black()
                })
                .on_click(move |_, _, cx| {
                    store_sel.update(cx, |st, cx| {
                        st.mobile_drawer_open = false;
                        st.dispatch(Action::SelectRoom(rid_sel.clone()), cx);
                        if is_voice {
                            st.dispatch(Action::RequestJoinVoice(rid_sel.clone()), cx);
                        }
                    });
                })
                .when(active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .w(px(3.0))
                            .h(px(16.0))
                            .rounded_r_full()
                            .bg(p.accent),
                    )
                })
                .when(unread > 0 && !active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(-8.0))
                            .w(px(3.0))
                            .h(px(8.0))
                            .rounded_r_full()
                            .bg(p.text),
                    )
                })
                .child(
                    div()
                        .w(px(if tall { TALL_PICTURE } else { 18.0 }))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el),
                )
                .child(with_last_message(tall, last_message, p,
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(rems(13.0 / 16.0))
                        .font_weight(if active || unread > 0 || mentions > 0 {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active || unread > 0 || mentions > 0 {
                            p.text
                        } else if muted {
                            p.faint
                        } else {
                            p.secondary
                        })
                        .truncate()
                        .child(rname),
                ))
                .when(has_trailing_idle, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .group_hover(group_id.clone(), |st| st.invisible())
                            .when_some(call_timer, |dd, timer_txt| {
                                dd.child(
                                    Text::metric(timer_txt)
                                        .text_size(rems(12.0 / 16.0))
                                        .weight(FontWeight::SEMIBOLD)
                                        .color(p.live),
                                )
                            })
                            .when(show_live_fallback, |dd| {
                                dd.child(Badge::mono("LIVE").variant(BadgeVariant::Success))
                            })
                            .when(is_pinned, |dd| {
                                dd.child(Icon::new(Lucide::Pin).size(px(11.0)).color(p.accent))
                            })
                            .when(muted, |dd| {
                                dd.child(Icon::new(Lucide::BellOff).size(px(12.0)).color(p.faint))
                            })
                            .when(mentions > 0 || unread > 0, |dd| {
                                dd.child(unread_pill(
                                    if mentions > 0 { mentions } else { unread },
                                    mentions > 0,
                                    p,
                                ))
                            }),
                    )
                }),
        )
        .child(
            div()
                .absolute()
                .right(px(4.0))
                .top(px(2.0))
                .bottom(px(2.0))
                .px_1()
                .rounded(p.scaled_radius(rems(0.25)))
                .bg(if active { p.active } else { p_hover })
                .when(menu_at.is_none(), |d| {
                    d.invisible().group_hover(group_id, |st| st.visible())
                })
                .flex()
                .items_center()
                .gap_0p5()
                .children(hover_btns),
        );

    let store_voice_ctx = store.clone();
    let store_video_ctx = store.clone();
    let store_open_chat_ctx = store.clone();
    let store_edit_ctx = store.clone();
    let rid_voice_ctx = rid.clone();
    let rid_video_ctx = rid.clone();
    let rid_open_chat_ctx = rid.clone();
    let rid_edit_ctx = rid.clone();

    let row = attach_tooltip(row, SharedString::from(format!("ch-mute-tip-{ix}")), mute_tip);
    let mut ctx = control_row_menu(
        ContextMenu::new(SharedString::from(format!("ch-ctx-{ix}"))),
        store,
        &rid,
        menu_at,
    )
        .full_width(true)
        .trigger(row)
        .item(
            DropdownMenuItem::new("Join Voice Call (Hushwire E2EE)")
                .icon(Lucide::Phone)
                .on_click(move |_, cx| {
                    store_voice_ctx.update(cx, |st, cx| {
                        st.dispatch(Action::SelectRoom(rid_voice_ctx.clone()), cx);
                        st.dispatch(Action::RequestJoinVoice(rid_voice_ctx.clone()), cx);
                    });
                }),
        )
        .item(
            DropdownMenuItem::new("Join Video Call (Hushwire E2EE)")
                .icon(Lucide::Video)
                .on_click(move |_, cx| {
                    store_video_ctx.update(cx, |st, cx| {
                        st.dispatch(Action::SelectRoom(rid_video_ctx.clone()), cx);
                        st.dispatch(Action::StartVideoCall(rid_video_ctx.clone()), cx);
                    });
                }),
        );
    if is_voice {
        ctx = ctx.item(
            DropdownMenuItem::new("Open Chat")
                .icon(Lucide::MessageSquare)
                .on_click(move |_, cx| {
                    store_open_chat_ctx.update(cx, |st, cx| {
                        st.call_chat_open = true;
                        st.dispatch(Action::SelectRoom(rid_open_chat_ctx.clone()), cx);
                    });
                }),
        );
    }
    let mut ctx = ctx
        .separator()
        .item(
            DropdownMenuItem::new("Edit Channel")
                .icon(Lucide::Settings)
                .on_click(move |_, cx| {
                    store_edit_ctx.update(cx, |st, cx| {
                        st.open_edit_or_overview_for_room(&rid_edit_ctx, cx);
                    });
                }),
        );
    if room.network == hushroom_core::network::Network::Cordn {
        ctx = ctx.item(
            DropdownMenuItem::new(if muted { "Unmute Channel" } else { "Mute Channel" })
                .icon(if muted { Lucide::Bell } else { Lucide::BellOff })
                .on_click(move |_, cx| {
                    store_mute.update(cx, |st, cx| {
                        if muted {
                            st.cordn_cmd(
                                CordnCommand::MuteChannel {
                                    room: rid_mute.clone(),
                                    muted: false,
                                },
                                cx,
                            );
                        } else {
                            st.mute_dialog_room = Some(rid_mute.clone());
                        }
                    });
                }),
        );
    }
    if can_pin {
        let store_pin = store.clone();
        let rid_pin = rid.clone();
        ctx = ctx.item(
            DropdownMenuItem::new(if is_pinned { "Unpin from Top" } else { "Pin to Top" })
                .icon(if is_pinned { Lucide::PinOff } else { Lucide::Pin })
                .on_click(move |_, cx| {
                    store_pin.update(cx, |st, cx| {
                        st.dispatch(
                            Action::Pin {
                                room: rid_pin.clone(),
                                pinned: !is_pinned,
                            },
                            cx,
                        );
                    });
                }),
        );
    }
    let ctx = ctx
        .item(
            DropdownMenuItem::new("Mark as Read")
                .icon(Lucide::Check)
                .on_click(move |_, cx| {
                    store_read.update(cx, |st, cx| {
                        st.dispatch(Action::MarkRead(rid_read.clone()), cx);
                    });
                }),
        )
        .separator()
        .item(
            DropdownMenuItem::new("Leave Group")
                .icon(Lucide::LogOut)
                .destructive(true)
                .on_click(move |_, cx| {
                    store_leave.update(cx, |st, cx| {
                        st.dispatch(Action::AskLeaveGroup(rid_leave.clone()), cx);
                    });
                }),
        );

    if room.people.is_empty() {
        ctx.into_any_element()
    } else {
        let people_rows: Vec<gpui::AnyElement> = {
            let s = store.read(cx);
            room.people
                .iter()
                .enumerate()
                .map(|(pix, vp)| {
                    let is_speaking = in_this_voice
                        && voice_state
                            .participants
                            .iter()
                            .any(|pt| (pt.id == vp.id || pt.person == vp.id) && pt.speaking);
                    let av_img = vp
                        .avatar
                        .as_deref()
                        .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));
                    let st_prof = store.clone();
                    let vp_prof = vp.id.clone();
                    let muted_local = volume::muted(&vp.id);
                    let st_m = store.clone();
                    let st_50 = store.clone();
                    let st_100 = store.clone();
                    let st_200 = store.clone();
                    let pid_m = vp.id.clone();
                    let pid_50 = vp.id.clone();
                    let pid_100 = vp.id.clone();
                    let pid_200 = vp.id.clone();

                    let row_el = Pressable::new(SharedString::from(format!("ch-vp-{ix}-{pix}")))
                        .role(Role::Button)
                        .aria_label(vp.name.clone())
                        .ml_6()
                        .mr_2()
                        .px_2()
                        .py_0p5()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(move |_, _, cx| {
                            st_prof.update(cx, |st, cx| {
                                st.dispatch(
                                    Action::ShowProfile {
                                        user: vp_prof.clone(),
                                        large: false,
                                    },
                                    cx,
                                );
                            });
                        })
                        .child(
                            div()
                                .rounded_full()
                                .p(px(1.0))
                                .border_1()
                                .border_color(if is_speaking {
                                    p.live
                                } else {
                                    gpui::transparent_black()
                                })
                                .child(render_avatar(
                                    av_img,
                                    &vp.name,
                                    20.0,
                                    None,
                                    None,
                                    p.sidebar,
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(if is_speaking { p.text } else { p.secondary })
                                .truncate()
                                .child(vp.name.clone()),
                        )
                        .when(vp.streaming, |d| {
                            d.child(Badge::new("LIVE").variant(BadgeVariant::Destructive))
                        })
                        .when(vp.muted || vp.server_muted || muted_local, |d| {
                            d.child(Icon::new(Lucide::MicOff).size(px(11.5)).color(p.danger))
                        })
                        .when(vp.deafened || vp.server_deafened, |d| {
                            d.child(Icon::new(Lucide::VolumeX).size(px(11.5)).color(p.danger))
                        });

                    let show_non_video = s.layout.effective_show_non_video_participants();
                    let already_watching_any = !s.stream_watch.watched.is_empty();
                    let st_prof_ctx = store.clone();
                    let st_dm_ctx = store.clone();
                    let st_pop_ctx = store.clone();
                    let st_nonvid_ctx = store.clone();
                    let pid_prof_ctx = vp.id.clone();
                    let pid_dm_ctx = vp.id.clone();
                    let pid_copy_ctx = vp.id.clone();
                    let pop_key = if vp.streaming {
                        format!("screen:{}", vp.id)
                    } else {
                        format!("cam:{}", vp.id)
                    };

                    let mut vp_ctx =
                        ContextMenu::new(SharedString::from(format!("ch-vp-ctx-{ix}-{pix}")))
                            .full_width(true)
                            .trigger(row_el);
                    if in_this_voice && vp.streaming {
                        let st_w1 = store.clone();
                        let pid_w1 = vp.id.clone();
                        vp_ctx = vp_ctx.item(
                            DropdownMenuItem::new("Watch Stream")
                                .icon(Lucide::ScreenShare)
                                .on_click(move |_, cx| {
                                    st_w1.update(cx, |st, cx| {
                                        st.watch_stream_by_user_or_person(&pid_w1, false, cx);
                                        st.dispatch(Action::GoToCall, cx);
                                    });
                                }),
                        );
                        if already_watching_any {
                            let st_w2 = store.clone();
                            let pid_w2 = vp.id.clone();
                            vp_ctx = vp_ctx.item(
                                DropdownMenuItem::new("Start Watching Multiple Streams")
                                    .icon(Lucide::Eye)
                                    .on_click(move |_, cx| {
                                        st_w2.update(cx, |st, cx| {
                                            st.watch_stream_by_user_or_person(&pid_w2, true, cx);
                                            st.dispatch(Action::GoToCall, cx);
                                        });
                                    }),
                            );
                        }
                        vp_ctx = vp_ctx.separator();
                    }
                    vp_ctx
                        .item(
                            DropdownMenuItem::new("Profile")
                                .icon(Lucide::User)
                                .on_click(move |_, cx| {
                                    st_prof_ctx.update(cx, |st, cx| {
                                        st.dispatch(
                                            Action::ShowProfile {
                                                user: pid_prof_ctx.clone(),
                                                large: false,
                                            },
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .item(
                            DropdownMenuItem::new("Message")
                                .icon(Lucide::MessageSquare)
                                .on_click(move |_, cx| {
                                    st_dm_ctx.update(cx, |st, cx| {
                                        st.dispatch(Action::MessagePerson(pid_dm_ctx.clone()), cx);
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            DropdownMenuItem::new(if muted_local {
                                "Unmute"
                            } else {
                                "Mute"
                            })
                            .icon(if muted_local {
                                Lucide::CheckSquare
                            } else {
                                Lucide::VolumeX
                            })
                            .on_click(move |_, cx| {
                                volume::mute(&pid_m, !muted_local);
                                st_m.update(cx, |_, cx| cx.notify());
                            }),
                        )
                        .item(
                            DropdownMenuItem::new("Volume: 50%")
                                .icon(Lucide::Volume1)
                                .on_click(move |_, cx| {
                                    volume::set(
                                        volume::Kind::Voice,
                                        &pid_50,
                                        volume::from_slider(50.0),
                                    );
                                    st_50.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .item(
                            DropdownMenuItem::new("Volume: 100%")
                                .icon(Lucide::Volume2)
                                .on_click(move |_, cx| {
                                    volume::set(
                                        volume::Kind::Voice,
                                        &pid_100,
                                        volume::from_slider(100.0),
                                    );
                                    st_100.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .item(
                            DropdownMenuItem::new("Volume: 200%")
                                .icon(Lucide::Volume2)
                                .on_click(move |_, cx| {
                                    volume::set(
                                        volume::Kind::Voice,
                                        &pid_200,
                                        volume::from_slider(200.0),
                                    );
                                    st_200.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .separator()
                        .item(
                            DropdownMenuItem::new("Pop Out")
                                .icon(Lucide::ExternalLink)
                                .on_click(move |_, cx| {
                                    st_pop_ctx.update(cx, |st, cx| {
                                        st.open_stream_popout(Some(pop_key.clone()), cx);
                                    });
                                }),
                        )
                        .item(
                            DropdownMenuItem::new("Show Non-Video Participants")
                                .icon(if show_non_video {
                                    Lucide::CheckSquare
                                } else {
                                    Lucide::EyeOff
                                })
                                .on_click(move |_, cx| {
                                    st_nonvid_ctx.update(cx, |st, cx| {
                                        let next =
                                            !st.layout.effective_show_non_video_participants();
                                        st.layout.show_non_video_participants = Some(next);
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            DropdownMenuItem::new("Copy User ID")
                                .icon(Lucide::Copy)
                                .on_click(move |_, cx| {
                                    copy_with_toast("user id", pid_copy_ctx.clone(), cx);
                                }),
                        )
                        .into_any_element()
                })
                .collect()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(ctx)
            .children(people_rows)
            .into_any_element()
    }
}

fn open_room_invite_popover(store: &Entity<HushroomStore>, rid: &str, cx: &mut App) {
    store.update(cx, |st, cx| {
        st.open_invite_for_room(rid, cx);
    });
}

/// The hover hint on a muted sidebar row: when its mute ends, as a time today
/// ("Muted until 4:32 PM") or with its day when that is later ("Muted until
/// Dec 13, 4:32 PM"). Empty when the room isn't muted, so the row gets none.
fn mute_hint<Tz: chrono::TimeZone>(
    muted: bool,
    until: Option<u64>,
    now: &chrono::DateTime<Tz>,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if !muted {
        return String::new();
    }
    let Some(end) = until
        .and_then(|secs| i64::try_from(secs).ok())
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map(|utc| utc.with_timezone(&now.timezone()))
    else {
        return "Muted until you unmute it".to_string();
    };
    let time = end.format("%-I:%M %p");
    if end.date_naive() == now.date_naive() {
        format!("Muted until {time}")
    } else if end.format("%Y").to_string() == now.format("%Y").to_string() {
        format!("Muted until {}, {time}", end.format("%b %-d"))
    } else {
        format!("Muted until {}, {time}", end.format("%b %-d, %Y"))
    }
}

#[cfg(test)]
mod mute_hint_tests {
    use super::mute_hint;
    use chrono::{FixedOffset, TimeZone};

    #[test]
    fn says_when_a_mute_ends() {
        let zone = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 12, 16, 17, 0).unwrap();
        let at = |y, mo, d, h, mi| {
            zone.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap().timestamp() as u64
        };
        assert_eq!(mute_hint(false, Some(at(2026, 12, 12, 16, 32)), &now), "");
        assert_eq!(
            mute_hint(true, Some(at(2026, 12, 12, 16, 32)), &now),
            "Muted until 4:32 PM"
        );
        assert_eq!(
            mute_hint(true, Some(at(2026, 12, 13, 9, 5)), &now),
            "Muted until Dec 13, 9:05 AM"
        );
        assert_eq!(
            mute_hint(true, Some(at(2027, 1, 2, 0, 0)), &now),
            "Muted until Jan 2, 2027, 12:00 AM"
        );
        assert_eq!(mute_hint(true, None, &now), "Muted until you unmute it");
    }
}
