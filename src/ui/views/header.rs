//! 48px Chat Header (`palette.chat`) with room icon/title, E2EE indicator,
//! topic popover, Pins popover, Invite Members popover (highlighting 2-party DM
//! -> Coordinator channel promotion when adding a 3rd member), Share Invite Link
//! auto-copy, Voice/Video call triggers, Member List / Profile toggle, and Search.

use std::sync::Arc;

use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, ControlSize, Side, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::text::Input;
use kit::ui::{
    Alert, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, DropdownMenu, DropdownMenuItem,
    HeaderBar, HeaderSurface, MarkdownView, Popover, Pressable, QrCode, Text,
    toast_error, toast_info,
};
use gpui::{rems, 
    App, Entity, FontWeight, MouseButton, RenderImage, Role, SharedString, div, prelude::*, px,
    svg,
};
use hushroom_core::{
    application::{Action, ChannelAsk},
    chat::CordnCommand,
};

use crate::ui::{
    store::{HushroomStore, shown_room_invite_link},
    theme::HushroomPalette,
    views::common::{TOUCH_ICON_BTN_PX, attach_tooltip, icon_btn, invite_copy_label, nostr_profile_url, popover_icon_trigger, render_avatar},
};

#[derive(Clone)]
struct HeaderPeer {
    id: String,
    name: String,
    avatar_img: Option<Arc<RenderImage>>,
    presence: Option<hushroom_core::chat::Presence>,
}

gpui::actions!(hushroom_search, [SearchScopeLeft, SearchScopeRight]);

struct SearchBindingsInitialized;
impl gpui::Global for SearchBindingsInitialized {}

/// Registers the message search's keybindings in `HushroomSearch >
/// AnthosInput`: left and right move the scope between This chat and All
/// chats rather than the caret, as the quick switcher's arrows walk its
/// tabs. Both are rebindable in settings.
pub fn ensure_search_keybindings(cx: &mut App) {
    kit::text::ensure_input_keybindings(cx);
    if cx.has_global::<SearchBindingsInitialized>() {
        return;
    }
    cx.set_global(SearchBindingsInitialized);
    let overrides = crate::ui::in_app_keys::overrides_of(cx);
    let mut bindings = Vec::new();
    for def in crate::ui::in_app_keys::DEFS
        .iter()
        .filter(|def| def.family == crate::ui::in_app_keys::Family::Search)
    {
        bindings.extend(crate::ui::in_app_keys::register_initial(cx, def, &overrides, || {
            search_action(def.id).expect("search actions cover the search family")
        }));
    }
    cx.bind_keys(bindings);
}

/// The gpui action a search-family shortcut dispatches, for the data-driven
/// registration and for live rebinding in settings.
pub(crate) fn search_action(id: &str) -> Option<Box<dyn gpui::Action>> {
    Some(match id {
        "search_scope_left" => Box::new(SearchScopeLeft),
        "search_scope_right" => Box::new(SearchScopeRight),
        _ => return None,
    })
}

pub fn render_header(
    store: &Entity<HushroomStore>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let topic_open_state = window.use_keyed_state("hdr-topic-open", cx, |_, _| false);
    let search_open_state = window.use_keyed_state("hdr-search-open", cx, |_, _| false);

    let (
        room_opt,
        pins_open,
        pins_state,
        add_people_open,
        add_people_error,
        add_people_adding,
        picker_query,
        found_people,
        current_group_link,
        invite_input,
        search_input,
        topic_text,
        is_admin,
        members_hidden,
        profile_panel_hidden,
        lists_members,
        one_to_one,
        can_voice,
        notice,
        graphics_notice,
        is_preview,
        invite_qr_open,
        header_peers,
        total_peer_count,
        pins_scroll,
    ) = {
        let s = store.read(cx);
        let room_opt = s.app.state.selected_room().cloned();
        let dm_avatar = room_opt
            .as_ref()
            .filter(|r| r.direct)
            .and_then(|r| r.avatar.as_deref());
        // When a call is live in the viewed room, the avatar stack shows who
        // is actually in the call rather than the room's member list — the
        // participants are resolved identities (name, pubkey, avatar) even
        // though the media layer is pseudonymous.
        let call_room_active = {
            let v = &s.app.state.voice;
            v.active()
                && !v.participants.is_empty()
                && room_opt
                    .as_ref()
                    .is_some_and(|r| v.room.as_deref() == Some(r.id.as_str()))
        };
        let (header_peers, total_peer_count): (Vec<HeaderPeer>, usize) = if call_room_active {
            let v = &s.app.state.voice;
            (
                v.participants
                    .iter()
                    .take(4)
                    .map(|pt| HeaderPeer {
                        id: pt.person.clone(),
                        name: pt.user.clone(),
                        avatar_img: s.resolve_peer_avatar_image(
                            &pt.person,
                            pt.avatar.as_deref(),
                            dm_avatar,
                        ),
                        presence: Some(hushroom_core::chat::Presence::Online),
                    })
                    .collect(),
                v.participants.len(),
            )
        } else {
            match s.app.state.members.as_ref() {
            Some(Ok(list)) if !list.is_empty() => (
                list.iter()
                    .take(4)
                    .map(|m| HeaderPeer {
                        id: m.id.clone(),
                        name: m.name.clone(),
                        avatar_img: s.resolve_peer_avatar_image(
                            &m.id,
                            m.avatar.as_deref(),
                            dm_avatar,
                        ),
                        presence: m.presence,
                    })
                    .collect(),
                list.len(),
            ),
            _ => room_opt
                .as_ref()
                .filter(|r| r.direct)
                .map(|r| {
                    let peer_id = r.person.clone().unwrap_or_else(|| r.id.clone());
                    (
                        vec![HeaderPeer {
                            id: peer_id.clone(),
                            name: r.name.clone(),
                            avatar_img: s.resolve_peer_avatar_image(
                                &peer_id,
                                r.avatar.as_deref(),
                                r.avatar.as_deref(),
                            ),
                            presence: r.presence,
                        }],
                        1usize,
                    )
                })
                .unwrap_or_default(),
            }
        };
        let topic_text = room_opt
            .as_ref()
            .and_then(|r| {
                let gid = r.id.strip_prefix("staircase:").unwrap_or(&r.id);
                s.app
                    .state
                    .cordn
                    .as_ref()
                    .and_then(|sc| {
                        sc.room_descriptions
                            .get(&r.id)
                            .or_else(|| sc.room_descriptions.get(gid))
                            .cloned()
                    })
                    .filter(|d| !d.is_empty())
            })
            .unwrap_or_default();
        let is_admin = room_opt.as_ref().is_some_and(|r| {
            s.app.state.cordn.as_ref().is_some_and(|sc| {
                let gid = r.id.strip_prefix("staircase:").unwrap_or(&r.id);
                sc.admin_rooms.contains(&r.id) || sc.admin_rooms.contains(gid)
            })
        });
        let can_voice = room_opt
            .as_ref()
            .is_some_and(|r| s.app.state.can_join_voice(&r.id));
        let current_group_link = room_opt.as_ref().and_then(|r| {
            s.app
                .state
                .cordn
                .as_ref()
                .and_then(|sc| shown_room_invite_link(sc, &r.id, &s.layout))
        });
        let add_people_error = s.app.state.add_people.as_ref().and_then(|ap| ap.error.clone());
        let add_people_adding = s.app.state.add_people.as_ref().is_some_and(|ap| ap.adding);
        let picker_query = s
            .app
            .state
            .people_search
            .as_ref()
            .map(|ps| ps.query.clone())
            .unwrap_or_default();
        let found_people: Vec<(hushroom_core::chat::Contact, Option<Arc<RenderImage>>)> = s
            .app
            .state
            .people_search
            .as_ref()
            .map(|ps| {
                ps.found
                    .iter()
                    .take(8)
                    .map(|c| {
                        let img = c
                            .avatar
                            .as_deref()
                            .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));
                        (c.clone(), img)
                    })
                    .collect()
            })
            .unwrap_or_default();
        (
            room_opt,
            s.pins_open,
            s.app.state.pins.clone(),
            s.add_people_open,
            add_people_error,
            add_people_adding,
            picker_query,
            found_people,
            current_group_link,
            s.invite_member_input.clone(),
            s.search_input.clone(),
            topic_text,
            is_admin,
            s.layout.members_hidden,
            s.layout.profile_panel_hidden,
            s.app.state.lists_members(),
            s.app.state.one_to_one().is_some(),
            can_voice,
            s.app.state.notice.clone(),
            s.graphics_notice.clone(),
            s.app.state.preview,
            s.invite_qr_open,
            header_peers,
            total_peer_count,
            s.pins_scroll.clone(),
        )
    };

    let invite_label = invite_copy_label(
        store.read(cx).layout.invite_link_style,
        &store.read(cx).layout.invite_link_custom.clone(),
    );

    let mut wrapper = div().w_full().min_w_0().flex().flex_col().flex_shrink_0();

    // Preview mode has no account behind it, so the only way out is an
    // explicit exit — kept visible on every platform rather than buried in
    // Settings.
    if is_preview {
        let store_exit = store.clone();
        wrapper = wrapper.child(
            div()
                .w_full()
                .px_3()
                .py_1p5()
                .bg(p.accent_soft)
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.text)
                        .child(Icon::new(Lucide::Sparkles).size(px(14.0)).color(p.accent))
                        .child("Local Preview — sample conversations, nothing is sent."),
                )
                .child(
                    Button::new("preview-exit-btn", "Exit Preview")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Secondary)
                        .icon(Lucide::LogOut)
                        .on_click(move |_, _, cx| {
                            store_exit.update(cx, |st, cx| {
                                st.dispatch(Action::Logout, cx);
                            });
                        }),
                ),
        );
    }

    if let Some(ref room) = room_opt {
        let rid = room.id.clone();
        let room_title = room.name.clone();
        let is_direct = room.direct;
        let is_voice_room = room.voice;
        let dm_nostr_url = is_direct
            .then(|| room.person.as_deref().and_then(nostr_profile_url))
            .flatten();
        // A group's own picture or emoji stands where the # would.
        let own_mark = (!is_direct && !is_voice_room)
            .then(|| {
                let s = store.read(cx);
                let details = s
                    .app
                    .state
                    .cordn
                    .as_ref()
                    .and_then(|sc| sc.room_details.get(&room.id));
                crate::ui::views::group_details::group_mark(s, details, &room.name, 20.0, &p)
            })
            .flatten();
        let has_details = !is_direct && !is_voice_room && {
            let s = store.read(cx);
            s.app.state.cordn.as_ref().is_some_and(|sc| {
                let gid = room.id.strip_prefix("staircase:").unwrap_or(&room.id);
                sc.room_details.contains_key(&room.id) || sc.room_details.contains_key(gid)
            })
        };
        let is_encrypted = room.encrypted;
        let member_count = room.members;
        let (in_call_here, cam_active, call_elapsed, call_timer) = {
            let s = store.read(cx);
            let v = &s.app.state.voice;
            let here = v.active() && v.room.as_deref() == Some(rid.as_str());
            let cam = here && v.camera_phase != hushroom_core::voice::CameraPhase::Off;
            let timer = s.room_call_elapsed_text(&rid);
            (here, cam, s.call_elapsed_text(), timer)
        };
        let narrow_header = f32::from(window.viewport_size().width) < 920.0;

        let store_edit = store.clone();
        let store_call = store.clone();
        let store_vid = store.clone();
        let store_pins_toggle = store.clone();
        let store_add = store.clone();
        let store_add_toggle = store.clone();
        let store_share = store.clone();
        let store_toggle_right = store.clone();
        let store_search = store.clone();

        let rid_edit = rid.clone();
        let rid_call = rid.clone();
        let rid_vid = rid.clone();
        let rid_add = rid.clone();
        let rid_share = rid.clone();

        let topic_open = *topic_open_state.read(cx);
        let topic_toggle = topic_open_state.clone();
        let p_hover = p.hover;

        // Pins popover content
        let pins_body: gpui::AnyElement = match pins_state.as_ref().and_then(|ps| ps.messages.as_ref()) {
            None => div()
                .p_3()
                .text_xs()
                .text_color(p.muted)
                .child("Loading pinned messages...")
                .into_any_element(),
            Some(Err(err)) => div()
                .p_3()
                .text_xs()
                .text_color(p.danger)
                .child(err.clone())
                .into_any_element(),
            Some(Ok(msgs)) if msgs.is_empty() => div()
                .p_3()
                .text_xs()
                .text_color(p.muted)
                .child("No pinned messages in this conversation yet.")
                .into_any_element(),
            Some(Ok(msgs)) => div()
                .w_full()
                .h(px((msgs.len() as f32 * 82.0).clamp(96.0, 320.0)))
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("hdr-pins-scroll-vp", &pins_scroll).child(
                        div()
                            .w_full()
                            .pr_2()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(msgs.iter().enumerate().map(|(ix, m)| {
                                let st_j = store.clone();
                                let st_u = store.clone();
                                let item_j = m.item.clone();
                                let item_u = m.item.clone();
                                div()
                                    .id(SharedString::from(format!("pin-card-{ix}")))
                                    .w_full()
                                    .p_2()
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .bg(p.sunken)
                                    .border_1()
                                    .border_color(p.line)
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
                                                    .child(format!("{}  ·  {}", m.author, m.time)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        Button::new(
                                                            SharedString::from(format!("pin-jump-{ix}")),
                                                            "Jump",
                                                        )
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Secondary)
                                                        .on_click(move |_, _, cx| {
                                                            st_j.update(cx, |st, cx| {
                                                                st.pins_open = false;
                                                                st.dispatch(
                                                                    Action::Jump(item_j.clone()),
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                    )
                                                    .when(m.can_pin, |d| {
                                                        d.child(icon_btn(
                                                            SharedString::from(format!("pin-unpin-{ix}")),
                                                            Lucide::X,
                                                            "Unpin message",
                                                            false,
                                                            Side::Left,
                                                            &p,
                                                            move |_, cx| {
                                                                st_u.update(cx, |st, cx| {
                                                                    st.dispatch(
                                                                        Action::PinMessage(item_u.clone()),
                                                                        cx,
                                                                    );
                                                                });
                                                            },
                                                        ))
                                                    }),
                                            ),
                                    )
                                    .child(
                                        MarkdownView::new(
                                            SharedString::from(format!("pin-md-{ix}")),
                                            m.body.clone(),
                                        )
                                        .compact(true),
                                    )
                                    .into_any_element()
                            })),
                    ),
                )
                .into_any_element(),
        };

        // Invite members popover content: who the search in the field
        // found, each row asking for its picture as it is drawn.
        let invite_list = add_people_open.then(|| {
            let can_invite = is_admin && !add_people_adding;
            let searching = picker_query.trim().len() >= 2;
            let rows: Vec<gpui::AnyElement> = found_people
                .iter()
                .enumerate()
                .map(|(ix, (contact, img))| {
                    let st_inv = store.clone();
                    let rid_row = rid.clone();
                    let target = contact.id.clone();
                    div()
                        .w_full()
                        .h(px(40.0))
                        .px_2()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .hover(move |d| d.bg(p.row_hover))
                        .child(render_avatar(
                            img.clone(),
                            &contact.name,
                            28.0,
                            None,
                            None,
                            p.panel,
                            &p,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .truncate()
                                        .child(contact.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(p.muted)
                                        .truncate()
                                        .child(contact.detail.clone()),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("inv-found-{ix}")), "Invite")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Secondary)
                                .disabled(!can_invite)
                                .on_click(move |_, _, cx| {
                                    st_inv.update(cx, |st, cx| {
                                        st.cordn_cmd(
                                            CordnCommand::InviteMembers {
                                                room: rid_row.clone(),
                                                targets: vec![target.clone()],
                                            },
                                            cx,
                                        );
                                        toast_info(
                                            "Sending invitation...",
                                            Some("A private join link will be sent if a direct invite is unavailable."),
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .into_any_element()
                })
                .collect();
            let mut list = div().w_full().flex().flex_col().gap_1();
            if searching && rows.is_empty() {
                list = list.child(
                    div()
                        .w_full()
                        .py_2()
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child("Asking the search relay — or no one by that name yet."),
                );
            }
            list.children(rows).into_any_element()
        });

        let store_inv_submit = store.clone();
        let store_inv_btn = store.clone();
        let rid_inv_submit = rid.clone();
        let rid_inv_btn = rid.clone();
        let store_cp_link = store.clone();
        let store_cp_code = store.clone();
        let rid_cp_link = rid.clone();
        let rid_cp_code = rid.clone();

        let invite_pop_content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2p5()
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
                            .child("Invite Members"),
                    )
                    .when(is_direct && member_count == 2, |d| {
                        d.child(Badge::new("3+ promotes DM -> Channel").variant(BadgeVariant::Warning))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new("hdr-invite-pubkey")
                                .state(&invite_input)
                                .placeholder("npub1..., nprofile1..., or hex pubkey")
                                .on_change(move |q, _, cx| {
                                    store_add.update(cx, |st, cx| {
                                        st.dispatch(Action::SearchPeople(q), cx);
                                    });
                                })
                                .on_submit(move |_, _, cx| {
                                    submit_manual_invite(&store_inv_submit, &rid_inv_submit, cx);
                                }),
                        ),
                    )
                    .child(
                        Button::new("hdr-invite-send-btn", "Invite")
                            .size(ButtonSize::Sm)
                            .disabled(add_people_adding || !is_admin)
                            .on_click(move |_, _, cx| {
                                submit_manual_invite(&store_inv_btn, &rid_inv_btn, cx);
                            }),
                    ),
            )
            // The other members refuse an addition from anyone but an admin,
            // so one is not offered: the link is how a member brings someone in.
            .when(!is_admin, |d| {
                d.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child("Only an admin of this group can add members. Send the invite link below, and an admin can let them in."),
                )
            })
            .when_some(add_people_error, |d, err| {
                d.child(Alert::destructive().title("Could not invite").description(err))
            })
            .when_some(invite_list, |d, list| d.child(list))
            .child(
                div()
                    .w_full()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.secondary)
                                    .child("Or Share an Invite Link"),
                            )
                            .when(current_group_link.is_some(), |d| {
                                let st_qr = store.clone();
                                d.child(
                                    Button::new(
                                        "inv-toggle-qr-btn",
                                        if invite_qr_open { "Hide QR" } else { "Show QR" },
                                    )
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::Share2)
                                    .on_click(move |_, _, cx| {
                                        st_qr.update(cx, |st, cx| {
                                            st.invite_qr_open = !st.invite_qr_open;
                                            cx.notify();
                                        });
                                    }),
                                )
                            }),
                    )
                    .when_some(current_group_link, |d, lnk| {
                        d.child(
                            div()
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded(p.scaled_radius(rems(0.375)))
                                .bg(p.sunken)
                                .border_1()
                                .border_color(p.line)
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .truncate()
                                .child(lnk.clone()),
                        )
                        .when(invite_qr_open, |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .py_2()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(QrCode::new(lnk).size(136.0))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(p.muted)
                                            .child("Scan with a Cordn app or Hushroom"),
                                    ),
                            )
                        })
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("inv-copy-web-link", invite_label.clone())
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::Link)
                                    .on_click(move |_, _, cx| {
                                        store_cp_link.update(cx, |st, cx| {
                                            st.copy_cordn_invite(rid_cp_link.clone(), true, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("inv-copy-cordn-code", "Copy cordn1 Code")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::Copy)
                                    .on_click(move |_, _, cx| {
                                        store_cp_code.update(cx, |st, cx| {
                                            st.copy_cordn_invite(rid_cp_code.clone(), false, cx);
                                        });
                                    }),
                            ),
                    ),
            );

        let store_search_clear = store.clone();
        let leading_el = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_2()
            .child(if is_direct {
                Icon::new(Lucide::AtSign)
                    .size(px(17.0))
                    .color(p.muted)
                    .into_any_element()
            } else if let Some(mark) = own_mark {
                mark
            } else if is_voice_room {
                Icon::new(Lucide::Volume2)
                    .size(px(17.0))
                    .color(p.live)
                    .into_any_element()
            } else {
                svg()
                    .path("hushroom/hash.svg")
                    .size(px(17.0))
                    .text_color(p.muted)
                    .into_any_element()
            })
            .child(if has_details {
                // A Cordn group's name opens its details.
                let st_details = store.clone();
                let rid_details = rid.clone();
                Pressable::new("hdr-room-name")
                    .role(Role::Button)
                    .aria_label("Group Details")
                    .min_w_0()
                    .px_1()
                    .rounded(p.scaled_radius(rems(0.25)))
                    .on_click(move |_, _, cx| {
                        st_details.update(cx, |st, cx| {
                            st.room_details_open = Some(rid_details.clone());
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .truncate()
                            .child(room_title),
                    )
                    .into_any_element()
            } else {
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .truncate()
                    .child(room_title)
                    .into_any_element()
            })
            .when(in_call_here || call_timer.is_some(), |d| {
                let st_expand = store.clone();
                let elapsed_chip = call_timer.clone().unwrap_or_else(|| call_elapsed.clone());
                let lbl = if in_call_here {
                    format!("In Call · {elapsed_chip}")
                } else {
                    format!("Live · {elapsed_chip}")
                };
                d.child(
                    Pressable::new("hdr-in-call-chip")
                        .role(Role::Button)
                        .aria_label(lbl.clone())
                        .flex_shrink_0()
                        .px_2()
                        .py_0p5()
                        .rounded(p.scaled_radius(rems(0.25)))
                        .bg(p.live.opacity(0.14))
                        .border_1()
                        .border_color(p.live.opacity(0.35))
                        .on_click(move |_, _, cx| {
                            st_expand.update(cx, |s, cx| {
                                s.call_stage_collapsed = false;
                                cx.notify();
                            });
                        })
                        .child(
                            Text::metric(lbl)
                                .text_size(px(11.0))
                                .weight(FontWeight::MEDIUM)
                                .color(p.live),
                        ),
                )
            })
            .when(is_encrypted, |d| {
                let st_sec = store.clone();
                d.child(attach_tooltip(
                    div()
                        .id("hdr-e2ee-btn-wrap")
                        .child(
                            Pressable::new("hdr-e2ee-btn")
                                .role(Role::Button)
                                .aria_label("End-to-end encrypted (MLS)")
                                .p_1()
                                .rounded(p.scaled_radius(rems(0.25)))
                                .on_click(move |_, _, cx| {
                                    st_sec.update(cx, |st, cx| {
                                        st.open_security_modal(cx);
                                    });
                                })
                                .child(Icon::new(Lucide::Shield).size(px(13.0)).color(p.live)),
                        ),
                    "hdr-e2ee-tip",
                    "End-to-end encrypted (MLS) · Click for Security & Invite QR",
                ))
            })
            .when(!is_direct && member_count > 0 && !narrow_header, |d| {
                d.child(
                    Badge::new(format!("{member_count} members")).variant(BadgeVariant::Secondary),
                )
            })
            .when(!topic_text.is_empty() && !narrow_header, |d| {
                let tt = topic_text.clone();
                d.child(div().w(px(1.0)).h(px(16.0)).bg(p.line)).child(
                    Popover::new("hdr-topic-pop")
                        .open(topic_open)
                        .side(Side::Bottom)
                        .align(Align::Start)
                        .width(px(360.0))
                        .on_open_change(move |open, _, cx| {
                            topic_toggle.update(cx, |b, _| *b = open);
                        })
                        .trigger(
                            div()
                                .id("hdr-topic-btn")
                                .max_w(px(320.0))
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .child(tt),
                        )
                        .content(
                            div().w_full().min_w_0().child(
                                MarkdownView::new("hdr-topic-md", topic_text.clone()).compact(true),
                            ),
                        ),
                )
            })
            .when(is_admin, |d| {
                d.child(icon_btn(
                    "hdr-edit-group-btn",
                    Lucide::Pencil,
                    if is_direct {
                        "Rename Conversation"
                    } else {
                        "Edit Group Name & Description"
                    },
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_edit.update(cx, |st, cx| {
                            st.dispatch(
                                Action::AskChannel(ChannelAsk::Edit(rid_edit.clone())),
                                cx,
                            );
                        });
                    },
                ))
            });

        let trailing_el = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .when(!header_peers.is_empty() && !narrow_header, |d| {
                let overflow = total_peer_count.saturating_sub(header_peers.len());
                let st_overflow = store.clone();
                let stack_row = div()
                    .id("hdr-presence-stack")
                    .mr_1()
                    .flex()
                    .items_center()
                    .children(header_peers.into_iter().enumerate().map(|(idx, peer)| {
                        let st_peer = store.clone();
                        let pid = peer.id.clone();
                        let tip: SharedString = format!("{} · View profile", peer.name).into();
                        attach_tooltip(
                            div()
                                .id(SharedString::from(format!("hdr-peer-wrap-{idx}")))
                                .when(idx > 0, |el| el.ml(px(-7.0)))
                                .child(
                                    Pressable::new(SharedString::from(format!("hdr-peer-{idx}")))
                                        .role(Role::Button)
                                        .aria_label(peer.name.clone())
                                        .p(px(1.5))
                                        .rounded_full()
                                        .bg(p.chat)
                                        .on_click(move |_, _, cx| {
                                            st_peer.update(cx, |s, cx| {
                                                s.dispatch(
                                                    Action::ShowProfile {
                                                        user: pid.clone(),
                                                        large: false,
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                        .child(render_avatar(
                                            peer.avatar_img,
                                            &peer.name,
                                            24.0,
                                            None,
                                            peer.presence,
                                            p.chat,
                                            &p,
                                        )),
                                ),
                            SharedString::from(format!("tip-hdr-peer-{idx}")),
                            tip,
                        )
                    }))
                    .when(overflow > 0, |el| {
                        el.child(attach_tooltip(
                            div()
                                .id("hdr-peer-overflow-wrap")
                                .ml(px(-6.0))
                                .child(
                                    Pressable::new("hdr-peer-overflow")
                                        .role(Role::Button)
                                        .aria_label(format!("+{overflow} more members"))
                                        .h(px(if cfg!(target_os = "android") { 34.0 } else { 27.0 }))
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(p.raised)
                                        .border_2()
                                        .border_color(p.chat)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(move |_, _, cx| {
                                            st_overflow.update(cx, |st, cx| {
                                                if st.app.state.one_to_one().is_some() {
                                                    st.layout.profile_panel_hidden =
                                                        !st.layout.profile_panel_hidden;
                                                    let show = !st.layout.profile_panel_hidden;
                                                    st.dispatch(Action::ShowProfilePanel(show), cx);
                                                } else {
                                                    st.layout.members_hidden =
                                                        !st.layout.members_hidden;
                                                }
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        })
                                        .child(
                                            Text::metric(format!("+{overflow}"))
                                                .text_size(px(10.5))
                                                .weight(FontWeight::BOLD)
                                                .color(p.secondary),
                                        ),
                                ),
                            "tip-hdr-peer-overflow",
                            if one_to_one {
                                "Toggle Peer Profile"
                            } else {
                                "Toggle Member List"
                            },
                        ))
                    });
                d.child(stack_row)
            })
            .when((can_voice || in_call_here) && !narrow_header, |d| {
                let store_call = store_call.clone();
                let store_vid = store_vid.clone();
                let rid_call = rid_call.clone();
                let rid_vid = rid_vid.clone();
                d.child(icon_btn(
                    "hdr-call-btn",
                    if in_call_here {
                        Lucide::PhoneOff
                    } else {
                        Lucide::Phone
                    },
                    if in_call_here {
                        "Leave Voice / Video Call"
                    } else {
                        "Start or Join Voice Call (Hushwire LiveKit E2EE)"
                    },
                    in_call_here,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_call.update(cx, |st, cx| {
                            if in_call_here {
                                st.dispatch(
                                    Action::Voice(hushroom_core::voice::Command::Leave),
                                    cx,
                                );
                            } else {
                                st.dispatch(Action::RequestJoinVoice(rid_call.clone()), cx);
                            }
                        });
                    },
                ))
                .child(icon_btn(
                    "hdr-video-btn",
                    if cam_active {
                        Lucide::VideoOff
                    } else {
                        Lucide::Video
                    },
                    if cam_active {
                        "Turn Off Camera"
                    } else if in_call_here {
                        "Turn On Camera"
                    } else {
                        "Start or Join Video Call (Hushwire LiveKit E2EE)"
                    },
                    cam_active,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_vid.update(cx, |st, cx| {
                            if in_call_here {
                                st.dispatch(
                                    Action::Voice(hushroom_core::voice::Command::Video(!cam_active)),
                                    cx,
                                );
                            } else {
                                st.dispatch(Action::StartVideoCall(rid_vid.clone()), cx);
                            }
                        });
                    },
                ))
            })
            .child(
                Popover::new("hdr-pins-pop")
                    .open(pins_open)
                    .side(Side::Bottom)
                    .align(Align::End)
                    .width(px(380.0))
                    .on_open_change(move |open, _, cx| {
                        store_pins_toggle.update(cx, |st, cx| {
                            st.pins_open = open;
                            if open {
                                st.add_people_open = false;
                                st.dispatch(Action::ShowPins(true), cx);
                                if let Some(sel) = st.app.state.selected.clone() {
                                    st.cordn_cmd(CordnCommand::Pins { room: sel }, cx);
                                }
                            } else {
                                st.dispatch(Action::ShowPins(false), cx);
                            }
                            cx.notify();
                        });
                    })
                    .trigger(popover_icon_trigger(
                        "hdr-pins-btn",
                        Lucide::Pin,
                        "Pinned Messages",
                        pins_open,
                        Side::Bottom,
                        &p,
                    ))
                    .content(pins_body),
            )
            .child(
                Popover::new("hdr-add-people-pop")
                    .open(add_people_open)
                    .side(Side::Bottom)
                    .align(Align::End)
                    .width(px(380.0))
                    .on_open_change(move |open, _, cx| {
                        store_add_toggle.update(cx, |st, cx| {
                            st.add_people_open = open;
                            if open {
                                st.pins_open = false;
                                st.dispatch(Action::OpenAddPeople, cx);
                                let q = st.invite_member_input.read(cx).content.to_string();
                                if !q.trim().is_empty() {
                                    st.dispatch(Action::SearchPeople(q), cx);
                                }
                                if st.backend.is_some() {
                                    st.cordn_cmd(
                                        CordnCommand::ShareInviteLink {
                                            room: rid_add.clone(),
                                            web_link: true,
                                        },
                                        cx,
                                    );
                                }
                            } else {
                                st.app.state.add_people = None;
                                st.app.state.people_search = None;
                            }
                            cx.notify();
                        });
                    })
                    .trigger(popover_icon_trigger(
                        "hdr-invite-btn",
                        Lucide::UserPlus,
                        "Invite Members",
                        add_people_open,
                        Side::Bottom,
                        &p,
                    ))
                    .content(invite_pop_content),
            )
            .when(!narrow_header, |d| {
                let store_share = store_share.clone();
                let rid_share = rid_share.clone();
                d.child(icon_btn(
                    "hdr-share-link-btn",
                    Lucide::Link,
                    &invite_label,
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_share.update(cx, |st, cx| {
                            st.copy_cordn_invite(rid_share.clone(), true, cx);
                        });
                    },
                ))
            })
            .when(narrow_header, |d| {
                let mut menu = DropdownMenu::new("hdr-overflow-menu")
                    .align(Align::End)
                    .trigger(
                        div()
                            .id("hdr-overflow-btn")
                            .w(px(if cfg!(target_os = "android") { TOUCH_ICON_BTN_PX } else { 28.0 }))
                            .h(px(if cfg!(target_os = "android") { TOUCH_ICON_BTN_PX } else { 28.0 }))
                            .rounded(p.scaled_radius(rems(0.375)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(move |st| st.bg(p_hover))
                            .child(
                                Icon::new(Lucide::MoreHorizontal)
                                    .size(px(15.5))
                                    .color(p.secondary),
                            ),
                    );
                if can_voice || in_call_here {
                    let st_c = store_call.clone();
                    let rid_c = rid_call.clone();
                    menu = menu.item(
                        DropdownMenuItem::new(if in_call_here {
                            "Leave Voice Call"
                        } else {
                            "Join Voice Call"
                        })
                        .icon(if in_call_here {
                            Lucide::PhoneOff
                        } else {
                            Lucide::Phone
                        })
                        .on_click(move |_, cx| {
                            st_c.update(cx, |st, cx| {
                                if in_call_here {
                                    st.dispatch(
                                        Action::Voice(hushroom_core::voice::Command::Leave),
                                        cx,
                                    );
                                } else {
                                    st.dispatch(Action::RequestJoinVoice(rid_c.clone()), cx);
                                }
                            });
                        }),
                    );
                    let st_v = store_vid.clone();
                    let rid_v = rid_vid.clone();
                    menu = menu.item(
                        DropdownMenuItem::new(if cam_active {
                            "Turn Off Camera"
                        } else if in_call_here {
                            "Turn On Camera"
                        } else {
                            "Join with Video"
                        })
                        .icon(if cam_active {
                            Lucide::VideoOff
                        } else {
                            Lucide::Video
                        })
                        .on_click(move |_, cx| {
                            st_v.update(cx, |st, cx| {
                                if in_call_here {
                                    st.dispatch(
                                        Action::Voice(hushroom_core::voice::Command::Video(
                                            !cam_active,
                                        )),
                                        cx,
                                    );
                                } else {
                                    st.dispatch(Action::StartVideoCall(rid_v.clone()), cx);
                                }
                            });
                        }),
                    );
                }
                let st_sh = store_share.clone();
                let rid_sh = rid_share.clone();
                d.child(
                    menu.item(
                        DropdownMenuItem::new(invite_label.clone())
                            .icon(Lucide::Link)
                            .on_click(move |_, cx| {
                                st_sh.update(cx, |st, cx| {
                                    st.copy_cordn_invite(rid_sh.clone(), true, cx);
                                });
                            }),
                    ),
                )
            })
            .when_some(dm_nostr_url, |d, url| {
                d.child(icon_btn(
                    "hdr-nostr-profile-btn",
                    Lucide::ExternalLink,
                    "View Nostr Profile",
                    false,
                    Side::Bottom,
                    &p,
                    move |_, _| crate::ui::browser::open(&url),
                ))
            })
            .when(lists_members || one_to_one, |d| {
                let active = if one_to_one {
                    !profile_panel_hidden
                } else {
                    !members_hidden
                };
                d.child(icon_btn(
                    "hdr-members-btn",
                    Lucide::Users,
                    if one_to_one {
                        "Toggle Peer Profile"
                    } else {
                        "Toggle Member List"
                    },
                    active,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_toggle_right.update(cx, |st, cx| {
                            if st.app.state.one_to_one().is_some() {
                                st.layout.profile_panel_hidden = !st.layout.profile_panel_hidden;
                                let show = !st.layout.profile_panel_hidden;
                                st.dispatch(Action::ShowProfilePanel(show), cx);
                            } else {
                                st.layout.members_hidden = !st.layout.members_hidden;
                            }
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                ))
            })
            .child({
                let store_search_ch = store_search.clone();
                let has_search_text = !search_input.read(cx).content.is_empty();
                let search_open = *search_open_state.read(cx);
                let search_collapsed =
                    cfg!(target_os = "android") && !search_open && !has_search_text;
                let si_clear = search_input.clone();
                let si_focus = search_input.clone();
                let si_open = search_input.clone();
                let si_collapse = search_input.clone();
                let so_open = search_open_state.clone();
                let so_close = search_open_state.clone();
                let st_search_close = store_search.clone();
                if search_collapsed {
                    icon_btn(
                        "hdr-search-btn",
                        Lucide::Search,
                        "Search messages",
                        false,
                        Side::Bottom,
                        &p,
                        move |window, cx| {
                            so_open.update(cx, |b, _| *b = true);
                            let fh = si_open.read(cx).focus_handle.clone();
                            window.focus(&fh, cx);
                        },
                    )
                } else {
                div()
                    .id("hdr-search-box")
                    .key_context("HushroomSearch")
                    .on_action({
                        let st = store_search.clone();
                        move |_: &SearchScopeLeft, _, cx| {
                            st.update(cx, |st, cx| {
                                st.dispatch(Action::SearchEverywhere(false), cx);
                            });
                        }
                    })
                    .on_action({
                        let st = store_search.clone();
                        move |_: &SearchScopeRight, _, cx| {
                            st.update(cx, |st, cx| {
                                st.dispatch(Action::SearchEverywhere(true), cx);
                            });
                        }
                    })
                    .w(px(if narrow_header { 144.0 } else { 210.0 }))
                    .h(px(if cfg!(target_os = "android") { TOUCH_ICON_BTN_PX } else { 28.0 }))
                    .px_2p5()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .bg(p.field)
                    .border_1()
                    .border_color(p.outline_field)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .on_key_down({
                        let si_esc = si_collapse.clone();
                        let so_esc = so_close.clone();
                        let st_esc = st_search_close.clone();
                        move |ev: &gpui::KeyDownEvent, window, cx| {
                            if !cfg!(target_os = "android") || ev.keystroke.key != "escape" {
                                return;
                            }
                            if has_search_text {
                                si_esc.update(cx, |i, cx| i.set_content("", cx));
                                st_esc.update(cx, |st, cx| {
                                    st.dispatch(Action::Search(String::new()), cx);
                                });
                            } else if search_open {
                                so_esc.update(cx, |b, _| *b = false);
                                window.blur(cx);
                            } else {
                                return;
                            }
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        let fh = si_focus.read(cx).focus_handle.clone();
                        if !fh.is_focused(window) {
                            window.focus(&fh, cx);
                        }
                    })
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new("hdr-search-input")
                                .state(&search_input)
                                .chromeless(true)
                                .with_control_size(ControlSize::Sm)
                                .placeholder(if cfg!(target_os = "android") {
                                    "Search"
                                } else {
                                    "Search messages..."
                                })
                                .on_change(move |q, _, cx| {
                                    store_search_ch.update(cx, |st, cx| {
                                        st.dispatch(Action::Search(q), cx);
                                    });
                                })
                                .on_submit(move |q, _, cx| {
                                    store_search.update(cx, |st, cx| {
                                        st.dispatch(Action::Search(q), cx);
                                    });
                                }),
                        ),
                    )
                    .when(has_search_text, |d| {
                        d.child(
                            div()
                                .id("hdr-search-clear-btn")
                                .w(px(if cfg!(target_os = "android") { 28.0 } else { 16.0 }))
                                .h(px(if cfg!(target_os = "android") { 28.0 } else { 16.0 }))
                                .flex_shrink_0()
                                .rounded(p.scaled_radius(rems(0.25)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |st| st.bg(p.hover))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    si_clear.update(cx, |i, cx| i.set_content("", cx));
                                    store_search_clear.update(cx, |st, cx| {
                                        st.dispatch(Action::Search(String::new()), cx);
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::X)
                                        .size(px(if cfg!(target_os = "android") { 14.0 } else { 11.5 }))
                                        .color(p.muted),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("hdr-search-trail")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(
                                cfg!(target_os = "android") && !has_search_text,
                                |d| {
                                    d.w(px(32.0))
                                        .h(px(32.0))
                                        .rounded(p.scaled_radius(rems(0.375)))
                                        .hover(move |st| st.bg(p.hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            move |_, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                so_close.update(cx, |b, _| *b = false);
                                                window.blur(cx);
                                            },
                                        )
                                        .child(
                                            Icon::new(Lucide::ChevronDown)
                                                .size(px(15.0))
                                                .color(p.muted),
                                        )
                                },
                            )
                            .when(
                                !(cfg!(target_os = "android") && !has_search_text),
                                |d| {
                                    d.child(
                                        Icon::new(Lucide::Search)
                                            .size(px(13.5))
                                            .color(p.muted),
                                    )
                                },
                            ),
                    )
                    .into_any_element()
                }
            });

        wrapper = wrapper.child(
            HeaderBar::new("chat-header")
                .height(48.0)
                .surface(HeaderSurface::Background)
                .leading(leading_el)
                .trailing(trailing_el),
        );
    }

    if let Some(msg) = notice.or(graphics_notice) {
        let store_dismiss = store.clone();
        wrapper = wrapper.child(
            div()
                .w_full()
                .px_3()
                .py_1p5()
                .bg(p.accent_soft)
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(p.text)
                        .child(Icon::new(Lucide::Info).size(px(14.0)).color(p.accent))
                        .child(msg),
                )
                .child(icon_btn(
                    "notice-dismiss",
                    Lucide::X,
                    "Dismiss",
                    false,
                    Side::Bottom,
                    &p,
                    move |_, cx| {
                        store_dismiss.update(cx, |st, cx| {
                            st.graphics_notice = None;
                            st.dispatch(Action::DismissNotice, cx);
                        });
                    },
                )),
        );
    }

    wrapper.into_any_element()
}

fn submit_manual_invite(store: &Entity<HushroomStore>, rid: &str, cx: &mut App) {
    store.update(cx, |st, cx| {
        let val = st.invite_member_input.read(cx).content.trim().to_owned();
        if val.is_empty() {
            toast_error("Enter an npub or hex pubkey", None::<&str>, cx);
            return;
        }
        if st.backend.is_none() {
            toast_error(
                "Not connected",
                Some("Sign in to invite members"),
                cx,
            );
            return;
        }
        st.cordn_cmd(
            CordnCommand::InviteMembers {
                room: rid.to_owned(),
                targets: vec![val],
            },
            cx,
        );
        st.invite_member_input.update(cx, |i, cx| i.set_content("", cx));
        toast_info(
            "Sending invitation...",
            Some("Fetching KeyPackage & posting MLS Welcome"),
            cx,
        );
    });
}
