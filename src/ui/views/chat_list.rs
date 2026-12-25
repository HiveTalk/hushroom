//! The sidebar layouts without the coordinator rail ([`SidebarLayout`]): one
//! list of every chat with a section for each folder, or a rail of folders
//! beside the chats of the one picked. The rows are the coordinator layout's,
//! from `sidebar`; this module lists the chats and draws what is around them.

use gpui::{App, Entity, FontWeight, Role, SharedString, Window, div, prelude::*, px, rems};
use hushroom_core::{
    application::{Action, AppState},
    chat::{self, ChatRoom, CordnCommand},
};
use kit::{
    base::StateStyle,
    icons::{Icon, Lucide},
    primitives::Side,
    scroll::SmoothScrollViewport,
    ui::{ContextMenu, DropdownMenuItem, Pressable, Separator},
};

use crate::ui::{
    layout_prefs::SidebarLayout,
    store::{HushroomStore, JoinTab},
    theme::HushroomPalette,
    views::common::{attach_tooltip, icon_btn, render_avatar, unread_pill},
};

/// What the folder sections' collapsed state is kept under in the layout,
/// beside each coordinator's categories.
pub const SECTIONS_KEY: &str = "\u{0}chats";
/// The collapse names of the two sections that are not folders.
pub const DMS_SECTION: &str = "\u{0}dms";
pub const GROUPS_SECTION: &str = "\u{0}groups";

/// Which chats the folder rail shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ChatFilter {
    #[default]
    All,
    Dms,
    Groups,
    /// The chats in one folder, by the folder's room id.
    Folder(String),
}

impl ChatFilter {
    pub fn admits(&self, room: &ChatRoom) -> bool {
        match self {
            ChatFilter::All => true,
            ChatFilter::Dms => room.direct,
            ChatFilter::Groups => !room.direct,
            ChatFilter::Folder(id) => room.category_id.as_deref() == Some(id.as_str()),
        }
    }
}

/// Every chat the account lists whose name holds `filter_q` (lower case):
/// direct messages first, the pinned ones first among them, then groups.
pub fn listed_rooms(state: &AppState, filter_q: &str) -> Vec<ChatRoom> {
    let mut rooms: Vec<ChatRoom> = state
        .rooms
        .iter()
        .filter(|room| !room.unlisted && room.parent.is_none())
        .filter(|room| filter_q.is_empty() || room.name.to_ascii_lowercase().contains(filter_q))
        .map(|room| (**room).clone())
        .collect();
    // Stable: the rest keep the order the backend lists them in.
    rooms.sort_by_key(|room| {
        (
            !room.direct,
            state
                .pinned
                .iter()
                .position(|id| *id == room.id)
                .unwrap_or(usize::MAX),
        )
    });
    rooms
}

/// The chats `filter` admits, as the folder rail lists them: pinned first,
/// then the unread ones, then the latest spoken in.
pub fn rail_rooms(state: &AppState, filter: &ChatFilter, filter_q: &str) -> Vec<ChatRoom> {
    let mut rooms: Vec<ChatRoom> = listed_rooms(state, filter_q)
        .into_iter()
        .filter(|room| filter.admits(room))
        .collect();
    rooms.sort_by_key(|room| {
        (
            state
                .pinned
                .iter()
                .position(|id| *id == room.id)
                .unwrap_or(usize::MAX),
            !(room.unread_badge() || room.mention_badge()),
            std::cmp::Reverse(room.last_active),
        )
    });
    rooms
}

/// The unread messages of `rooms` a badge counts, and whether any mention
/// this account.
pub fn unread_of<'a>(rooms: impl Iterator<Item = &'a ChatRoom>) -> (u64, bool) {
    rooms.fold((0, false), |(count, mention), room| {
        if room.mention_badge() {
            (count + room.mentions.max(1), true)
        } else if room.unread_badge() {
            (count + room.unread, mention)
        } else {
            (count, mention)
        }
    })
}

/// A coordinator to make a folder from: folders are the account's, but the
/// dialog that makes one opens from a place that can hold it.
pub fn folder_place(state: &AppState) -> Option<String> {
    state.servers.first().map(|server| server.id.clone())
}

/// What a click on a listed chat asks for. The lists without the
/// coordinator rail hold the chats of every coordinator and the DMs
/// together, while a room is only selected where it's listed, so one listed
/// elsewhere is gone to first.
pub fn select_where_listed(layout: SidebarLayout, state: &AppState, action: Action) -> Action {
    match action {
        Action::SelectRoom(id)
            if layout != SidebarLayout::Coordinators
                && state
                    .rooms
                    .iter()
                    .any(|room| room.id == id && !state.in_scope(room)) =>
        {
            Action::Open(id)
        }
        action => action,
    }
}

/// A folder heading being dragged in the folder sections, drawn under the
/// pointer as its name.
#[derive(Clone)]
pub struct FolderDrag {
    id: String,
    name: SharedString,
}

impl Render for FolderDrag {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = cx.global::<HushroomPalette>();
        div()
            .px_2p5()
            .py_1()
            .rounded(p.scaled_radius(rems(0.375)))
            .bg(p.panel)
            .border_1()
            .border_color(p.accent)
            .text_size(rems(11.0 / 16.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text)
            .child(self.name.to_uppercase())
    }
}

/// The folder order once `moved` is dropped on `onto`: in `onto`'s place,
/// so after it going down and before it going up. None when nothing moves.
pub fn reordered(order: &[String], moved: &str, onto: &str) -> Option<Vec<String>> {
    let from = order.iter().position(|id| id == moved)?;
    let to = order.iter().position(|id| id == onto)?;
    if from == to {
        return None;
    }
    let mut next = order.to_vec();
    let id = next.remove(from);
    next.insert(to, id);
    Some(next)
}

/// Makes a folder's heading draggable onto another folder's, which moves it
/// there in the account's folder list.
pub fn draggable_folder(
    store: &Entity<HushroomStore>,
    folder: &str,
    name: &str,
    cix: usize,
    heading: gpui::AnyElement,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let drag = FolderDrag {
        id: folder.to_owned(),
        name: SharedString::from(name.to_owned()),
    };
    let onto = folder.to_owned();
    let store = store.clone();
    let accent = p.accent;
    div()
        .id(SharedString::from(format!("folder-drag-{cix}")))
        .w_full()
        .border_t_2()
        .border_color(gpui::transparent_black())
        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .drag_over::<FolderDrag>(move |style, _, _, _| style.border_color(accent))
        .on_drop(move |drag: &FolderDrag, _, cx| {
            store.update(cx, |st, cx| st.move_folder(&drag.id, &onto, cx));
        })
        .child(heading)
        .into_any_element()
}

/// What the folder rail's pick is called, as the list heads it.
pub fn filter_title(state: &AppState, filter: &ChatFilter) -> String {
    match filter {
        ChatFilter::All => "All Chats".to_owned(),
        ChatFilter::Dms => "Direct Messages".to_owned(),
        ChatFilter::Groups => "Groups".to_owned(),
        ChatFilter::Folder(id) => state
            .rooms
            .iter()
            .find(|room| room.category_id.as_deref() == Some(id.as_str()))
            .map(|room| room.category.clone())
            .or_else(|| {
                #[cfg(feature = "cordn")]
                {
                    let fid = hushroom_core::cordn_chat::parse_folder(id)?;
                    state.cordn.as_ref().and_then(|snap| {
                        snap.folders
                            .live_folders()
                            .into_iter()
                            .find(|folder| folder.id == fid)
                            .map(|folder| folder.name.value.clone())
                    })
                }
                #[cfg(not(feature = "cordn"))]
                None
            })
            .unwrap_or_else(|| "Folder".to_owned()),
    }
}

/// The bar above the chats in the two layouts: their title and what makes
/// something new.
pub fn render_top_bar(
    store: &Entity<HushroomStore>,
    layout: SidebarLayout,
    title: String,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let (place, inbox_open, rail_folded, has_sidebar_toggle) = {
        let s = store.read(cx);
        let toggles = matches!(layout, SidebarLayout::FolderRail | SidebarLayout::Sections);
        (
            folder_place(&s.app.state),
            s.inbox_open,
            toggles && !s.sidebar_open,
            toggles,
        )
    };
    // Beside the title, the rail of folders — or, in the sections layout,
    // the sections themselves — folds away and comes back with one button,
    // as Signal's does; lit while the sidebar is out.
    let store_rail = store.clone();
    let unfold = has_sidebar_toggle.then(|| {
        let folders = layout == SidebarLayout::FolderRail;
        icon_btn(
            "chats-show-folders-btn",
            Lucide::Menu,
            match (folders, rail_folded) {
                (true, true) => "Show Folders",
                (true, false) => "Hide Folders",
                (false, true) => "Show Sidebar",
                (false, false) => "Hide Sidebar",
            },
            !rail_folded,
            Side::Bottom,
            p,
            move |window, cx| {
                store_rail.update(cx, |st, cx| st.toggle_sidebar(window, cx));
            },
        )
    });
    let store_read = store.clone();
    let store_group = store.clone();
    let store_inbox = store.clone();
    let mut buttons = div().flex().items_center().gap_0p5().child(icon_btn(
        "chats-mark-read-btn",
        Lucide::CheckCheck,
        "Mark All Read",
        false,
        Side::Bottom,
        p,
        move |_, cx| {
            store_read.update(cx, |st, cx| {
                let unread: Vec<String> = st
                    .app
                    .state
                    .rooms
                    .iter()
                    .filter(|room| room.unread > 0 || room.mentions > 0)
                    .map(|room| room.id.clone())
                    .collect();
                for room in unread {
                    st.dispatch(Action::MarkRead(room), cx);
                }
            });
        },
    ));
    // A folder is the account's own, wherever its groups are; the dialog
    // only needs a coordinator to hang off.
    if let Some(place) = place {
        let store_folder = store.clone();
        buttons = buttons.child(icon_btn(
            "chats-new-folder-btn",
            Lucide::FolderPlus,
            "New Folder",
            false,
            Side::Bottom,
            p,
            move |_, cx| {
                store_folder.update(cx, |st, cx| {
                    st.dispatch(
                        Action::NewChannel {
                            place: place.clone(),
                            kind: chat::ChannelKind::Category,
                        },
                        cx,
                    );
                });
            },
        ));
    }
    if layout == SidebarLayout::Sections {
        buttons = buttons.child(icon_btn(
            "chats-inbox-btn",
            Lucide::Inbox,
            "Inbox & Invitations (Ctrl+I)",
            inbox_open,
            Side::Bottom,
            p,
            move |_, cx| {
                store_inbox.update(cx, |st, cx| st.toggle_inbox(cx));
            },
        ));
    }
    buttons = buttons.child(icon_btn(
        "chats-new-btn",
        Lucide::Plus,
        "Join Invite, Create Group, Start DM, or Add Coordinator",
        false,
        Side::Bottom,
        p,
        move |_, cx| {
            store_group.update(cx, |st, cx| {
                st.join_tab = JoinTab::JoinLink;
                st.dispatch(Action::OpenJoinServer, cx);
            });
        },
    ));
    div()
        .w_full()
        .h(px(48.0))
        .flex_shrink_0()
        .pl_3()
        .pr_2()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .border_b_1()
        .border_color(p.line)
        .when(has_sidebar_toggle, |d| d.pl_1p5())
        .children(unfold)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(p.text)
                .truncate()
                .child(title),
        )
        .child(buttons)
        .into_any_element()
}

/// The heading of the direct messages or of the groups in no folder:
/// folds them away, and shows what is unread in them while it does.
pub fn render_section_header(
    store: &Entity<HushroomStore>,
    section: &'static str,
    label: &'static str,
    unread: (u64, bool),
    p: &HushroomPalette,
    cx: &App,
) -> (gpui::AnyElement, bool) {
    let collapsed = store.read(cx).is_channel_collapsed(SECTIONS_KEY, section);
    let store_toggle = store.clone();
    let header = Pressable::new(SharedString::from(format!("chats-sec-{}", label)))
        .role(Role::Button)
        .aria_label(label)
        .open(!collapsed)
        .w_full()
        .px_3()
        .pt_2p5()
        .pb_1()
        .flex()
        .items_center()
        .gap_1()
        .on_click(move |_, _, cx| {
            store_toggle.update(cx, |st, cx| {
                st.toggle_category_collapsed(SECTIONS_KEY, section, cx);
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
                .child(label.to_uppercase()),
        )
        .when(collapsed && unread.0 > 0, |d| {
            d.child(unread_pill(unread.0, unread.1, p))
        });
    (header.into_any_element(), collapsed)
}

/// A chat's picture, or its initials: a person's for a direct message, the
/// group's own for a group.
fn room_picture(
    s: &HushroomStore,
    room: &ChatRoom,
    size: f32,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    if room.direct {
        let img = room
            .avatar
            .as_deref()
            .and_then(|url| s.images.get_or_queue(url, &s.app.state.pictures));
        return render_avatar(img, &room.name, size, None, room.presence, p.rail, p);
    }
    let details = s
        .app
        .state
        .cordn
        .as_ref()
        .and_then(|snap| snap.room_details.get(&room.id));
    crate::ui::views::group_details::group_mark(s, details, &room.name, size, p)
        .unwrap_or_else(|| render_avatar(None, &room.name, size, None, None, p.rail, p))
}

/// The folder sections folded to a column of the chats' pictures, larger
/// than the rows': what the sidebar shows while it is closed.
pub fn render_avatar_column(
    store: &Entity<HushroomStore>,
    _window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (tiles, scroll_state, inbox_open, inbox_count, events_open, events_count) = {
        let s = store.read(cx);
        let selected = s.app.state.selected.clone();
        let tiles: Vec<gpui::AnyElement> = listed_rooms(&s.app.state, "")
            .iter()
            .enumerate()
            .map(|(ix, room)| {
                let active = selected.as_deref() == Some(room.id.as_str());
                let (unread, mention) = unread_of(std::iter::once(room));
                let in_call = !room.people.is_empty();
                let store_sel = store.clone();
                let rid = room.id.clone();
                let is_voice = room.voice;
                let tile = Pressable::new(SharedString::from(format!("chats-col-{ix}")))
                    .role(Role::Button)
                    .aria_label(room.name.clone())
                    .selected(active)
                    .state_style(StateStyle::new().selected(|st| st.border_color(p.accent)))
                    .relative()
                    .w(px(52.0))
                    .h(px(52.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if active {
                        p.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, cx| {
                        store_sel.update(cx, |st, cx| {
                            st.dispatch(Action::SelectRoom(rid.clone()), cx);
                            if is_voice {
                                st.dispatch(Action::RequestJoinVoice(rid.clone()), cx);
                            }
                        });
                    })
                    .child(room_picture(s, room, 44.0, &p))
                    .when(unread > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-4.0))
                                .right(px(-6.0))
                                .child(unread_pill(unread, mention, &p)),
                        )
                    })
                    .when(in_call, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(-2.0))
                                .left(px(-2.0))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded_full()
                                .border_2()
                                .border_color(p.rail)
                                .bg(p.live)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(Lucide::Phone).size(px(9.0)).color(p.on_accent)),
                        )
                    });
                attach_tooltip(
                    div()
                        .id(SharedString::from(format!("chats-col-wrap-{ix}")))
                        .child(tile),
                    SharedString::from(format!("chats-col-tip-{ix}")),
                    room.name.clone(),
                )
                .into_any_element()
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
            tiles,
            s.rail_scroll.clone(),
            s.inbox_open,
            inbox_count,
            s.events_page_showing(),
            events_count,
        )
    };
    let store_inbox = store.clone();
    let store_expand = store.clone();
    let store_add = store.clone();
    let store_events = store.clone();
    div()
        .w(px(72.0))
        .h_full()
        .flex_shrink_0()
        .bg(p.rail)
        .flex()
        .flex_col()
        .items_center()
        // Pinned like the coordinator rail's own: the sidebar back open at
        // the top, the inbox below the chats, both outside the scroll.
        .child(
            div()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(attach_tooltip(
                    div().id("chats-col-expand-btn-wrap").child(
                        Pressable::new("chats-col-expand-btn")
                            .role(Role::Button)
                            .aria_label("Show Sidebar")
                            .w(px(42.0))
                            .h(px(42.0))
                            .rounded(p.scaled_radius(px(12.0)))
                            .bg(p.raised)
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(move |_, window, cx| {
                                store_expand.update(cx, |st, cx| st.toggle_sidebar(window, cx));
                            })
                            .child(Icon::new(Lucide::Menu).size(px(19.0)).color(p.text)),
                    ),
                    "chats-col-expand-tip",
                    "Show Sidebar",
                )),
        )
        .child(div().w(px(32.0)).child(Separator::horizontal()))
        .child(
            div().flex_1().w_full().min_h_0().child(
                SmoothScrollViewport::new("chats-col-scroll", &scroll_state).child(
                    div()
                        .w_full()
                        .py_2()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .children(tiles),
                ),
            ),
        )
        .child(div().w(px(32.0)).child(Separator::horizontal()))
        .child(
            div()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(attach_tooltip(
                    div().id("chats-col-add-btn-wrap").child(
                        Pressable::new("chats-col-add-btn")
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
                    "chats-col-add-tip",
                    "Join Invite, Create Group, Start DM, or Add Coordinator",
                )),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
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
                    div().id("chats-col-inbox-btn-wrap").child(
                        Pressable::new("chats-col-inbox-btn")
                            .role(Role::Button)
                            .aria_label("Inbox & Invitations")
                            .selected(inbox_open)
                            .state_style(
                                StateStyle::new()
                                    .selected(|st| st.bg(p.active).border_color(p.accent)),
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
                            .child(Icon::new(Lucide::Inbox).size(px(19.0)).color(
                                if inbox_open || inbox_count > 0 {
                                    p.accent
                                } else {
                                    p.secondary
                                },
                            )),
                    ),
                    "chats-col-inbox-tip",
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
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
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
                    div().id("chats-col-events-btn-wrap").child(
                        Pressable::new("chats-col-events-btn")
                            .role(Role::Button)
                            .aria_label("Events: the calendar of every group")
                            .selected(events_open)
                            .state_style(
                                StateStyle::new()
                                    .selected(|st| st.bg(p.active).border_color(p.accent)),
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
                                Icon::new(Lucide::CalendarDays)
                                    .size(px(19.0))
                                    .color(if events_open { p.accent } else { p.secondary }),
                            ),
                    ),
                    "chats-col-events-tip",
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

/// One pick of the folder rail.
struct RailTile {
    filter: ChatFilter,
    label: String,
    icon: Lucide,
}

/// The rail of folders: All, DMs, Groups and each folder, with what is
/// unread in each, then making a folder, joining or making a chat, and the
/// inbox.
pub fn render_folder_rail(
    store: &Entity<HushroomStore>,
    _window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (tiles, scroll_state, place, inbox_open, inbox_count, events_open, events_count) = {
        let s = store.read(cx);
        let state = &s.app.state;
        let mut picks = vec![
            RailTile {
                filter: ChatFilter::All,
                label: "All".to_owned(),
                icon: Lucide::Layers,
            },
            RailTile {
                filter: ChatFilter::Dms,
                label: "DMs".to_owned(),
                icon: Lucide::MessageSquare,
            },
            RailTile {
                filter: ChatFilter::Groups,
                label: "Groups".to_owned(),
                icon: Lucide::Users,
            },
        ];
        picks.extend(s.app.all_categories().into_iter().map(|cat| RailTile {
            filter: ChatFilter::Folder(cat.id),
            label: cat.name,
            icon: Lucide::Folder,
        }));
        let listed = listed_rooms(state, "");
        let place = folder_place(state);
        let folder_order: Vec<String> = state
            .cordn
            .as_ref()
            .map(|snap| {
                snap.folders
                    .live_folders()
                    .into_iter()
                    .map(|folder| folder.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let tiles: Vec<gpui::AnyElement> = picks
            .into_iter()
            .enumerate()
            .map(|(ix, pick)| {
                let active = s.chat_filter == pick.filter;
                let (unread, mention) =
                    unread_of(listed.iter().filter(|room| pick.filter.admits(room)));
                let store_pick = store.clone();
                let filter = pick.filter.clone();
                let tile = Pressable::new(SharedString::from(format!("folder-rail-{ix}")))
                    .role(Role::Button)
                    .aria_label(pick.label.clone())
                    .selected(active)
                    .state_style(
                        StateStyle::new()
                            .hover(|st| st.bg(p.hover))
                            .selected(|st| st.bg(p.active)),
                    )
                    .relative()
                    .w(px(60.0))
                    .min_h(px(54.0))
                    .py_1()
                    .rounded(p.scaled_radius(px(12.0)))
                    .bg(if active {
                        p.active
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .on_click(move |_, _, cx| {
                        store_pick.update(cx, |st, cx| {
                            st.chat_filter = filter.clone();
                            cx.notify();
                        });
                    })
                    .child(Icon::new(pick.icon).size(px(20.0)).color(if active {
                        p.accent
                    } else {
                        p.secondary
                    }))
                    .child(
                        div()
                            .max_w(px(56.0))
                            .text_size(rems(10.0 / 16.0))
                            .text_color(if active { p.text } else { p.muted })
                            .truncate()
                            .child(pick.label.clone()),
                    )
                    .when(unread > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(2.0))
                                .right(px(2.0))
                                .child(unread_pill(unread, mention, &p)),
                        )
                    });
                // A folder's tile carries the sections layout's category
                // menu; All, DMs and Groups are not folders and go without.
                let tile_el: gpui::AnyElement = match &pick.filter {
                    ChatFilter::Folder(cat_id) => {
                        let cat_id = cat_id.clone();
                        let fid = cat_id
                            .strip_prefix("staircase:folder:")
                            .unwrap_or(cat_id.as_str())
                            .to_owned();
                        let pos = folder_order.iter().position(|id| id == &fid);
                        let folder_count = folder_order.len();
                        let has_unread = !s.app.unread_in_category(&cat_id).is_empty();
                        let cat_id_mark = cat_id.clone();
                        let cat_id_ren = cat_id.clone();
                        let st_mark = store.clone();
                        let st_ren = store.clone();
                        let st_new = store.clone();
                        let st_up = store.clone();
                        let st_dn = store.clone();
                        let st_del = store.clone();
                        let fid_up = fid.clone();
                        let fid_dn = fid.clone();
                        let fid_del = fid.clone();
                        let mut cmenu =
                            ContextMenu::new(SharedString::from(format!("folder-rail-ctx-{ix}")))
                                .full_width(true)
                                .trigger(tile);
                        if has_unread {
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
                        let mut cmenu = cmenu.item(
                            DropdownMenuItem::new("Rename Category")
                                .icon(Lucide::Pencil)
                                .on_click(move |_, cx| {
                                    st_ren.update(cx, |st, cx| {
                                        st.open_edit_or_overview_for_room(&cat_id_ren, cx);
                                    });
                                }),
                        );
                        if let Some(place) = place.clone() {
                            cmenu = cmenu.item(
                                DropdownMenuItem::new("Create Category")
                                    .icon(Lucide::FolderPlus)
                                    .on_click(move |_, cx| {
                                        st_new.update(cx, |st, cx| {
                                            st.dispatch(
                                                Action::NewChannel {
                                                    place: place.clone(),
                                                    kind: chat::ChannelKind::Category,
                                                },
                                                cx,
                                            );
                                        });
                                    }),
                            );
                        }
                        if pos.is_some_and(|pos| pos > 0) {
                            cmenu = cmenu.item(
                                DropdownMenuItem::new("Move Category Up")
                                    .icon(Lucide::ArrowUp)
                                    .on_click(move |_, cx| {
                                        st_up.update(cx, |st, cx| {
                                            if let Some(snap) = st.app.state.cordn.as_ref() {
                                                let stamp =
                                                    (hushroom_core::clock::now_ms() / 1000) as i64;
                                                let by =
                                                    snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                                let mut order: Vec<String> = snap
                                                    .folders
                                                    .live_folders()
                                                    .into_iter()
                                                    .map(|folder| folder.id.clone())
                                                    .collect();
                                                if let Some(pos) =
                                                    order.iter().position(|id| id == &fid_up)
                                                    && pos > 0
                                                {
                                                    order.swap(pos, pos - 1);
                                                    let next =
                                                        snap.folders.reorder(&order, stamp, by);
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
                        if pos.is_some_and(|pos| pos + 1 < folder_count) {
                            cmenu = cmenu.item(
                                DropdownMenuItem::new("Move Category Down")
                                    .icon(Lucide::ArrowDown)
                                    .on_click(move |_, cx| {
                                        st_dn.update(cx, |st, cx| {
                                            if let Some(snap) = st.app.state.cordn.as_ref() {
                                                let stamp =
                                                    (hushroom_core::clock::now_ms() / 1000) as i64;
                                                let by =
                                                    snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                                let mut order: Vec<String> = snap
                                                    .folders
                                                    .live_folders()
                                                    .into_iter()
                                                    .map(|folder| folder.id.clone())
                                                    .collect();
                                                if let Some(pos) =
                                                    order.iter().position(|id| id == &fid_dn)
                                                    && pos + 1 < order.len()
                                                {
                                                    order.swap(pos, pos + 1);
                                                    let next =
                                                        snap.folders.reorder(&order, stamp, by);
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
                                                let stamp =
                                                    (hushroom_core::clock::now_ms() / 1000) as i64;
                                                let by =
                                                    snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                                let next =
                                                    snap.folders.delete_folder(&fid_del, stamp, by);
                                                st.cordn_cmd(
                                                    CordnCommand::SaveFolders { folders: next },
                                                    cx,
                                                );
                                            }
                                        });
                                    }),
                            )
                            .into_any_element()
                    }
                    _ => tile.into_any_element(),
                };
                attach_tooltip(
                    div()
                        .id(SharedString::from(format!("folder-rail-wrap-{ix}")))
                        .child(tile_el),
                    SharedString::from(format!("folder-rail-tip-{ix}")),
                    pick.label,
                )
                .into_any_element()
            })
            .collect();
        let inbox_count = s.pending_invite_count() as u64
            + state
                .rooms
                .iter()
                .filter(|r| r.mention_badge() || (r.direct && r.unread_badge()))
                .count() as u64;
        let events_count = crate::ui::views::events_page::count(
            &state.calendars,
            &state.rooms,
            crate::ui::views::calendar::now_seconds(),
        ) as u64;
        (
            tiles,
            s.rail_scroll.clone(),
            place,
            s.inbox_open,
            inbox_count,
            s.events_page_showing(),
            events_count,
        )
    };

    let store_add = store.clone();
    let store_inbox = store.clone();
    let store_events = store.clone();
    div()
        .w(px(72.0))
        .h_full()
        .flex_shrink_0()
        .bg(p.rail)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div().flex_1().w_full().min_h_0().child(
                SmoothScrollViewport::new("folder-rail-scroll", &scroll_state).child(
                    div()
                        .w_full()
                        .py_2()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .children(tiles)
                        .when_some(place, |d, place| {
                            let store_folder = store.clone();
                            d.child(icon_btn(
                                "folder-rail-new-btn",
                                Lucide::FolderPlus,
                                "New Folder",
                                false,
                                Side::Right,
                                &p,
                                move |_, cx| {
                                    store_folder.update(cx, |st, cx| {
                                        st.dispatch(
                                            Action::NewChannel {
                                                place: place.clone(),
                                                kind: chat::ChannelKind::Category,
                                            },
                                            cx,
                                        );
                                    });
                                },
                            ))
                        }),
                ),
            ),
        )
        .child(div().w(px(32.0)).child(Separator::horizontal()))
        .child(
            div()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(attach_tooltip(
                    div().id("folder-rail-add-btn-wrap").child(
                        Pressable::new("folder-rail-add-btn")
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
                    "folder-rail-add-tip",
                    "Join Invite, Create Group, Start DM, or Add Coordinator",
                )),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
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
                    div().id("folder-rail-inbox-btn-wrap").child(
                        Pressable::new("folder-rail-inbox-btn")
                            .role(Role::Button)
                            .aria_label("Inbox & Invitations")
                            .selected(inbox_open)
                            .state_style(
                                StateStyle::new()
                                    .selected(|st| st.bg(p.active).border_color(p.accent)),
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
                            .child(Icon::new(Lucide::Inbox).size(px(19.0)).color(
                                if inbox_open || inbox_count > 0 {
                                    p.accent
                                } else {
                                    p.secondary
                                },
                            )),
                    ),
                    "folder-rail-inbox-tip",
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
        .child(
            div()
                .relative()
                .w_full()
                .h(px(48.0))
                .flex_shrink_0()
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
                    div().id("folder-rail-events-btn-wrap").child(
                        Pressable::new("folder-rail-events-btn")
                            .role(Role::Button)
                            .aria_label("Events: the calendar of every group")
                            .selected(events_open)
                            .state_style(
                                StateStyle::new()
                                    .selected(|st| st.bg(p.active).border_color(p.accent)),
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
                                Icon::new(Lucide::CalendarDays)
                                    .size(px(19.0))
                                    .color(if events_open { p.accent } else { p.secondary }),
                            ),
                    ),
                    "folder-rail-events-tip",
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

    fn room(id: &str, direct: bool, folder: Option<&str>) -> ChatRoom {
        let mut room = crate::ui::tests::test_room(id, id, direct, 3);
        room.direct = direct;
        room.category_id = folder.map(std::sync::Arc::from);
        room
    }

    #[test]
    fn a_dropped_folder_takes_the_place_of_the_one_it_lands_on() {
        let order: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(reordered(&order, "a", "c").unwrap(), ["b", "c", "a", "d"]);
        assert_eq!(reordered(&order, "d", "b").unwrap(), ["a", "d", "b", "c"]);
        assert!(reordered(&order, "b", "b").is_none());
        assert!(reordered(&order, "x", "b").is_none());
    }

    #[test]
    fn a_filter_admits_its_chats() {
        let dm = room("dm", true, None);
        let loose = room("g1", false, None);
        let filed = room("g2", false, Some("staircase:folder:a"));
        assert!(ChatFilter::All.admits(&dm) && ChatFilter::All.admits(&filed));
        assert!(ChatFilter::Dms.admits(&dm) && !ChatFilter::Dms.admits(&loose));
        assert!(ChatFilter::Groups.admits(&loose) && !ChatFilter::Groups.admits(&dm));
        let folder = ChatFilter::Folder("staircase:folder:a".to_owned());
        assert!(folder.admits(&filed) && !folder.admits(&loose));
    }

    #[test]
    fn the_rail_lists_pinned_then_unread_then_latest() {
        let mut state = AppState::default();
        let mut old = room("old", false, None);
        old.last_active = 10;
        let mut new = room("new", false, None);
        new.last_active = 20;
        let mut unread = room("unread", false, None);
        unread.last_active = 5;
        unread.unread = 3;
        let mut pinned = room("pinned", true, None);
        pinned.last_active = 1;
        state.pinned = vec!["pinned".to_owned()];
        state.rooms = [old, new, unread, pinned]
            .into_iter()
            .map(std::sync::Arc::new)
            .collect();
        let order: Vec<String> = rail_rooms(&state, &ChatFilter::All, "")
            .into_iter()
            .map(|room| room.id)
            .collect();
        assert_eq!(order, ["pinned", "unread", "new", "old"]);
    }

    #[test]
    fn a_chat_listed_elsewhere_is_gone_to_in_the_new_layouts() {
        let mut state = AppState::default();
        state.rooms = [room("dm", true, None), room("g1", false, None)]
            .into_iter()
            .map(std::sync::Arc::new)
            .collect();
        state.servers = vec![std::sync::Arc::new(hushroom_core::chat::ChatServer {
            id: "coord".to_owned(),
            channels: vec!["g1".to_owned()],
            ..Default::default()
        })];
        state.navigation = hushroom_core::application::Navigation::DirectMessages;
        let pick = |layout, id: &str| {
            select_where_listed(layout, &state, Action::SelectRoom(id.to_owned()))
        };
        assert!(matches!(pick(SidebarLayout::Sections, "g1"), Action::Open(id) if id == "g1"));
        assert!(matches!(pick(SidebarLayout::FolderRail, "g1"), Action::Open(id) if id == "g1"));
        // Where it's listed already, or in the coordinator rail, it's selected.
        assert!(matches!(
            pick(SidebarLayout::Sections, "dm"),
            Action::SelectRoom(_)
        ));
        assert!(matches!(
            pick(SidebarLayout::Coordinators, "g1"),
            Action::SelectRoom(_)
        ));
    }
}
