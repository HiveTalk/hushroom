//! Modal dialogs: Quick Switcher, Unified Cordn Join / Create / DM / Coordinator
//! dialog, Edit Group Channel dialog, Create Poll dialog, Forward Message dialog,
//! User Profile card modal, Image Lightbox, and AlertDialog confirmations.

use kit::base::{StateStyle, resolve_viewport};
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::text::Input;
use kit::ui::{
    AlertDialog, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Dialog,
    Kbd, Lightbox, LightboxSlide, ModalShell, Pressable, QrCode, SearchInput, Switch, toast_error,
    toast_info,
};
use gpui::{
    App, Entity, FontWeight, KeyDownEvent, MouseButton, Role, SharedString, Window, div,
    prelude::*, px,
};
use hushroom_core::{
    application::{Action, ChannelAsk, POLL_DURATION_LABELS, Place, PollEdit},
    chat::{ChannelSettings, CordnCommand},
};

use crate::ui::{
    image_view,
    store::{JoinTab, SwitcherFilter, HushroomStore, shown_room_invite_link},
    theme::HushroomPalette,
    views::{
        call_stage,
        common::{invite_copy_label, SegmentedTab, copy_with_toast, render_avatar, segmented_tabs, short_id},
        message_row::render_video_controls_bar,
        people_directory, profile_card,
    },
};

pub fn render_dialogs(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let duration_state = window.use_keyed_state("mute-duration-sel", cx, |_, _| 3600i64);
    let prof_qr_open_state = window.use_keyed_state("prof-qr-open", cx, |_, _| false);
    let s = store.read(cx);

    let mut nodes: Vec<gpui::AnyElement> = Vec::new();

    // 1. Quick Switcher (Ctrl+K) using ModalPortal + live switcher_places() + SwitcherFilter + SearchInput
    if let Some(ref switcher_q) = s.app.state.switcher {
        let filter = s.switcher_filter;
        let selected_idx = s.switcher_selected_idx;
        let switcher_scroll = s.switcher_scroll.clone();
        let mut raw_places = s.app.state.switcher_places();
        if switcher_q.trim().is_empty() {
            for r in &s.app.state.rooms {
                if !r.locked
                    && !raw_places
                        .iter()
                        .any(|pl| matches!(pl, Place::Room(existing) if existing.id == r.id))
                {
                    raw_places.push(Place::Room(r));
                }
            }
            for srv in &s.app.state.servers {
                if !raw_places
                    .iter()
                    .any(|pl| matches!(pl, Place::Server(existing) if existing.id == srv.id))
                {
                    raw_places.push(Place::Server(srv));
                }
            }
        }
        let places: Vec<_> = raw_places
            .into_iter()
            .filter(|pl| match (filter, pl) {
                (SwitcherFilter::All, _) => true,
                (SwitcherFilter::DirectMessages, Place::Room(r)) => r.direct,
                (SwitcherFilter::Channels, Place::Room(r)) => !r.direct,
                (SwitcherFilter::Coordinators, Place::Server(_)) => true,
                _ => false,
            })
            .collect();
        let switcher_input = s.switcher_input.clone();
        let st_close = store.clone();
        let st_in = store.clone();
        let st_sub = store.clone();
        let st_filter = store.clone();
        let st_key = store.clone();
        let place_ids: Vec<String> = places
            .iter()
            .map(|pl| match pl {
                Place::Room(r) => r.id.clone(),
                Place::Server(srv) => srv.id.clone(),
            })
            .collect();
        let total_places = place_ids.len();
        let active_target_id = place_ids
            .get(selected_idx.min(total_places.saturating_sub(1)))
            .cloned()
            .or_else(|| place_ids.first().cloned());

        let filter_idx = match filter {
            SwitcherFilter::All => 0,
            SwitcherFilter::DirectMessages => 1,
            SwitcherFilter::Channels => 2,
            SwitcherFilter::Coordinators => 3,
        };

        let results_body: gpui::AnyElement = if places.is_empty() {
            div()
                .w_full()
                .py_4()
                .px_3()
                .rounded_lg()
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_center()
                .gap_2p5()
                .child(Icon::new(Lucide::Search).size(px(16.0)).color(p.muted))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child("No matching destinations"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(p.muted)
                                .child("Try a different filter tab or search query."),
                        ),
                )
                .into_any_element()
        } else {
            let rows: Vec<gpui::AnyElement> = places
                .iter()
                .enumerate()
                .map(|(ix, pl)| {
                    let (pl_id, pl_name, kind_label, icon) = match pl {
                        Place::Room(r) => (
                            r.id.clone(),
                            r.name.clone(),
                            if r.direct { "1:1 DM" } else { "Channel" },
                            if r.direct {
                                Lucide::AtSign
                            } else {
                                Lucide::Hash
                            },
                        ),
                        Place::Server(srv) => (
                            srv.id.clone(),
                            srv.name.clone(),
                            "Coordinator",
                            Lucide::Server,
                        ),
                    };
                    let is_highlighted = ix == selected_idx;
                    let st_click = store.clone();
                    Pressable::new(SharedString::from(format!("qs-row-{ix}")))
                        .role(Role::ListBoxOption)
                        .aria_label(pl_name.clone())
                        .selected(is_highlighted)
                        .state_style(
                            StateStyle::new().selected(|s| s.bg(p.active).text_color(p.text)),
                        )
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(if is_highlighted {
                            p.active
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_, _, cx| {
                            st_click.update(cx, |s, cx| {
                                s.dispatch(Action::SwitchTo(pl_id.clone()), cx);
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(Icon::new(icon).size(px(14.0)).color(p.accent))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .truncate()
                                        .child(pl_name),
                                ),
                        )
                        .child(Badge::new(kind_label).variant(BadgeVariant::Secondary))
                        .into_any_element()
                })
                .collect();

            div()
                .w_full()
                .h(px((total_places as f32 * 36.0 + 4.0).clamp(44.0, 240.0)))
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("qs-results-scroll-vp", &switcher_scroll).child(
                        div()
                            .w_full()
                            .pr_1()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .children(rows),
                    ),
                )
                .into_any_element()
        };

        let place_ids_for_keys = place_ids.clone();
        let target_enter = active_target_id.clone();

        nodes.push(
            ModalShell::new("quick-switcher-modal")
                .open(true)
                .width(px(500.0))
                .max_body_height(px(420.0))
                .show_close_button(false)
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_close.update(cx, |s, cx| s.dispatch(Action::CloseSwitcher, cx));
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                            match ev.keystroke.key.as_str() {
                                "down" if total_places > 0 => {
                                    st_key.update(cx, |s, cx| {
                                        s.switcher_selected_idx =
                                            (s.switcher_selected_idx + 1) % total_places;
                                        cx.notify();
                                    });
                                }
                                "up" if total_places > 0 => {
                                    st_key.update(cx, |s, cx| {
                                        s.switcher_selected_idx = if s.switcher_selected_idx == 0 {
                                            total_places - 1
                                        } else {
                                            s.switcher_selected_idx - 1
                                        };
                                        cx.notify();
                                    });
                                }
                                "enter" => {
                                    st_key.update(cx, |s, cx| {
                                        if let Some(id) = place_ids_for_keys.get(s.switcher_selected_idx) {
                                            s.dispatch(Action::SwitchTo(id.clone()), cx);
                                        }
                                    });
                                }
                                _ => {}
                            }
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div().flex_1().min_w_0().child(
                                        SearchInput::new("qs-input")
                                            .state(&switcher_input)
                                            .with_control_size(ControlSize::Sm)
                                            .placeholder(
                                                "Jump to DM (@), Channel (#), or Coordinator (*)...",
                                            )
                                            .clearable(true)
                                            .on_change(move |q, _, cx| {
                                                st_in.update(cx, |s, cx| {
                                                    s.switcher_selected_idx = 0;
                                                    s.dispatch(Action::SearchSwitcher(q), cx);
                                                });
                                            })
                                            .on_submit(move |_, _, cx| {
                                                if let Some(ref target) = target_enter {
                                                    st_sub.update(cx, |s, cx| {
                                                        s.dispatch(
                                                            Action::SwitchTo(target.clone()),
                                                            cx,
                                                        );
                                                    });
                                                }
                                            }),
                                    ),
                                )
                                .child(Kbd::new("Esc")),
                        )
                        .child(segmented_tabs(
                            "qs-filter-tabs",
                            vec![
                                SegmentedTab::new("qsf-all", "All", filter_idx == 0),
                                SegmentedTab::new("qsf-dm", "DMs", filter_idx == 1)
                                    .icon(Lucide::AtSign),
                                SegmentedTab::new("qsf-ch", "Channels", filter_idx == 2)
                                    .icon(Lucide::Hash),
                                SegmentedTab::new("qsf-co", "Coordinators", filter_idx == 3)
                                    .icon(Lucide::Server),
                            ],
                            &p,
                            move |idx, _, cx| {
                                st_filter.update(cx, |s, cx| {
                                    s.switcher_filter = match idx {
                                        1 => SwitcherFilter::DirectMessages,
                                        2 => SwitcherFilter::Channels,
                                        3 => SwitcherFilter::Coordinators,
                                        _ => SwitcherFilter::All,
                                    };
                                    s.switcher_selected_idx = 0;
                                    cx.notify();
                                });
                            },
                        ))
                        .child(results_body),
                )
                .into_any_element(),
        );
    }

    // 1b. Security, MLS Ratchet & Invite QR Modal (opened from Top-Left Server Dropdown / E2EE Shield)
    if s.security_modal_open {
        let selected_room = s.app.state.selected_room().cloned();
        let one_to_one = s.app.state.one_to_one().cloned();
        let room_ref = selected_room.as_ref();
        let rname = room_ref
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "Coordinator Channel".to_owned());
        let rdirect = room_ref.is_some_and(|r| r.direct);
        let rmembers = room_ref.map(|r| r.members).unwrap_or(1);
        let rid = room_ref.map(|r| r.id.clone()).unwrap_or_default();
        let room_invite_link = selected_room.as_ref().and_then(|r| {
            s.app
                .state
                .cordn
                .as_ref()
                .and_then(|sc| shown_room_invite_link(sc, &r.id, &s.layout))
        });
        let peer_pk = one_to_one
            .as_ref()
            .and_then(|d| d.person.clone())
            .unwrap_or_default();
        let qr_payload = if rdirect && !peer_pk.is_empty() {
            peer_pk
        } else {
            room_invite_link
                .unwrap_or_else(|| hushroom_core::application::network_id(&rid).to_owned())
        };

        let st_close_sec = store.clone();
        let st_cp_link = store.clone();
        let st_cp_code = store.clone();
        let rid_link = rid.clone();
        let rid_code = rid.clone();

        let kv_row = |label: &'static str, value: String, p: &HushroomPalette| {
            div()
                .w_full()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child(label),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(value),
                )
        };

        let sec_title = if rdirect {
            format!("@{rname}")
        } else {
            format!("#{rname}")
        };
        let mut sec_modal = ModalShell::new("security-invite-qr-modal")
            .open(true)
            .width(px(420.0))
            .title(sec_title)
            .description("End-to-End Encrypted MLS Ratchet")
            .show_close_button(true)
            .on_open_change(move |open, _, cx| {
                if !open {
                    st_close_sec.update(cx, |s, cx| {
                        s.security_modal_open = false;
                        cx.notify();
                    });
                }
            })
            .when(!qr_payload.is_empty(), |m| {
                m.child(
                    div()
                        .w_full()
                        .py_3()
                        .rounded_lg()
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(QrCode::new(qr_payload.clone()).size(156.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .child(if rdirect {
                                    "Peer Identity QR"
                                } else {
                                    "Cordn Group Invite QR"
                                }),
                        ),
                )
            })
            .child(
                div()
                    .w_full()
                    .rounded_lg()
                    .bg(p.sunken)
                    .border_1()
                    .border_color(p.line)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(p.line)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.muted)
                                    .child("Protocol"),
                            )
                            .child(
                                Badge::new("MLS (RFC 9420) · NIP-59")
                                    .variant(BadgeVariant::Success),
                            ),
                    )
                    .child(kv_row(
                        "Topology",
                        if rdirect {
                            "2-Party Direct Message".to_owned()
                        } else {
                            "Coordinator Group Channel (3+ members)".to_owned()
                        },
                        &p,
                    ))
                    .child(kv_row(
                        "Active Leaves",
                        format!("{rmembers} verified participants"),
                        &p,
                    ))
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.muted)
                                    .child("Room ID"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .truncate()
                                    .child(short_id(hushroom_core::application::network_id(&rid))),
                            ),
                    ),
            );

        if !rid.is_empty() {
            sec_modal = sec_modal.footer(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            Button::new("sec-modal-copy-link", invite_copy_label(store.read(cx).layout.invite_link_style, &store.read(cx).layout.invite_link_custom))
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Default)
                                .icon(Lucide::Link)
                                .full_width(true)
                                .on_click(move |_, _, cx| {
                                    st_cp_link.update(cx, |s, cx| {
                                        s.copy_cordn_invite(rid_link.clone(), true, cx);
                                    });
                                }),
                        ),
                    )
                    .child(
                        div().flex_1().child(
                            Button::new("sec-modal-copy-code", "Copy cordn1 Code")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Secondary)
                                .icon(Lucide::Copy)
                                .full_width(true)
                                .on_click(move |_, _, cx| {
                                    st_cp_code.update(cx, |s, cx| {
                                        s.copy_cordn_invite(rid_code.clone(), false, cx);
                                    });
                                }),
                        ),
                    ),
            );
        }

        nodes.push(sec_modal.into_any_element());
    }

    // 2. Unified Cordn Join / Create Group / New DM / Add Coordinator Dialog
    if s.app.state.join.is_some() {
        let jtab = s.join_tab;
        let tab_idx = match jtab {
            JoinTab::JoinLink => 0,
            JoinTab::CreateGroup => 1,
            JoinTab::NewDm => 2,
            JoinTab::AddCoordinator => 3,
        };

        let join_link_input = s.join_link_input.clone();
        let cg_name = s.create_group_name_input.clone();
        let cg_topic = s.create_group_topic_input.clone();
        let dm_pk = s.new_dm_pubkey_input.clone();
        let dm_scroll = s.dm_contacts_scroll.clone();
        let dm_target_now = s.new_dm_pubkey_input.read(cx).content.trim().to_owned();
        let dm_pictures = s.app.state.pictures.clone();
        let ac_pk = s.add_coord_pubkey_input.clone();
        let ac_label = s.add_coord_label_input.clone();
        let ac_relay = s.add_coord_relay_input.clone();

        let contacts = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| sc.contacts.clone())
            .unwrap_or_default();
        let coordinators = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| sc.coordinators.clone())
            .unwrap_or_default();

        let body: gpui::AnyElement = match jtab {
            JoinTab::JoinLink => div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Paste a cordn1... invite code or web invite link to request entry."),
                )
                .child(
                    Input::new("dlg-join-link")
                        .state(&join_link_input)
                        .placeholder("cordn1..."),
                )
                .into_any_element(),

            JoinTab::CreateGroup => {
                let is_voice_group = s.create_group_is_voice;
                let st_type = store.clone();
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("Create a new MLS encrypted group channel on your default Cordn coordinator."),
                    )
                    .child(segmented_tabs(
                        "create-group-type-tabs",
                        vec![
                            SegmentedTab::new("cgt-text", "# Text Channel", !is_voice_group),
                            SegmentedTab::new(
                                "cgt-voice",
                                "🔊 Live Voice & Video Channel",
                                is_voice_group,
                            ),
                        ],
                        &p,
                        move |idx, _, cx| {
                            st_type.update(cx, |st, cx| {
                                st.create_group_is_voice = idx == 1;
                                cx.notify();
                            });
                        },
                    ))
                    .child(
                        Input::new("dlg-cg-name")
                            .state(&cg_name)
                            .placeholder(if is_voice_group {
                                "Voice/video channel name (e.g. Lounge)"
                            } else {
                                "Group name (e.g. Builders)"
                            }),
                    )
                    .child(
                        Input::new("dlg-cg-topic")
                            .state(&cg_topic)
                            .placeholder("Optional topic or description"),
                    )
                    .child(coordinator_disclosure(
                        "cg",
                        s.create_group_show_advanced,
                        s.create_group_coordinator.as_deref(),
                        &coordinators,
                        store,
                        &p,
                        |st: &mut HushroomStore, v: Option<String>| st.create_group_coordinator = v,
                        |st: &mut HushroomStore, v: bool| st.create_group_show_advanced = v,
                    ))
                    .into_any_element()
            }

            JoinTab::NewDm => div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Enter recipient npub1... or 64-hex pubkey — or tap a contact below — then Start DM opens the 2-party encrypted DM."),
                )
                .child(
                    Input::new("dlg-dm-target")
                        .state(&dm_pk)
                        .placeholder("npub1... or hex pubkey"),
                )
                .when(!contacts.is_empty(), |d| {
                    let contact_count = contacts.len();
                    d.child(
                        div()
                            .w_full()
                            .h(px((contact_count as f32 * 30.0).clamp(60.0, 150.0)))
                            .rounded_md()
                            .border_1()
                            .border_color(p.line)
                            .bg(p.sunken)
                            .p_1()
                            .flex()
                            .flex_col()
                            .child(
                                SmoothScrollViewport::new("dlg-dm-contacts-vp", &dm_scroll).child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .children(contacts.into_iter().enumerate().map(|(cix, c)| {
                                let st_dm = store.clone();
                                let pk = c.id.clone();
                                let sel =
                                    !dm_target_now.is_empty() && dm_target_now == c.id;
                                let av = c
                                    .avatar
                                    .as_deref()
                                    .and_then(|u| s.images.get_or_queue(u, &dm_pictures));
                                Pressable::new(SharedString::from(format!("dlg-dm-c-{cix}")))
                                    .role(Role::Button)
                                    .aria_label(c.name.clone())
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(p.sunken)
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .on_click(move |_, _, cx| {
                                        st_dm.update(cx, |s, cx| {
                                            s.new_dm_pubkey_input.update(cx, |i, cx| {
                                                i.set_content(pk.clone(), cx);
                                            });
                                        });
                                    })
                                    .child(render_avatar(av, &c.name, 26.0, None, None, p.panel, &p))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if sel {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if sel { p.accent } else { p.text })
                                                    .truncate()
                                                    .child(c.name),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(p.muted)
                                                    .truncate()
                                                    .child(short_id(&c.detail)),
                                            ),
                                    )
                                    .when(sel, |d| {
                                        d.child(
                                            Icon::new(Lucide::Check)
                                                .size(px(12.0))
                                                .color(p.accent),
                                        )
                                    })
                            })),
                                        ),
                            ),
                    )
                })
                .child(people_directory::render_people_directory(s, store, &p, cx))
                .child(coordinator_disclosure(
                    "dm",
                    s.new_dm_show_advanced,
                    s.new_dm_coordinator.as_deref(),
                    &coordinators,
                    store,
                    &p,
                    |st: &mut HushroomStore, v: Option<String>| st.new_dm_coordinator = v,
                    |st: &mut HushroomStore, v: bool| st.new_dm_show_advanced = v,
                ))
                .into_any_element(),

            JoinTab::AddCoordinator => div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Connect to another Cordn Coordinator (acts like a server in your rail)."),
                )
                .child(
                    Input::new("dlg-coord-pk")
                        .state(&ac_pk)
                        .placeholder("cordn1…, nprofile1…, npub1…, hex, or invite URL"),
                )
                .child(
                    Input::new("dlg-coord-label")
                        .state(&ac_label)
                        .placeholder("Label (optional)"),
                )
                .child(
                    Input::new("dlg-coord-relay")
                        .state(&ac_relay)
                        .placeholder("Relay wss://... (optional)"),
                )
                .into_any_element(),
        };

        let confirm_label = match jtab {
            JoinTab::JoinLink => "Join Group",
            JoinTab::CreateGroup => "Create Group",
            JoinTab::NewDm => "Start DM",
            JoinTab::AddCoordinator => "Add Coordinator",
        };
        let st_tab = store.clone();
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();

        nodes.push(
            Dialog::new("cordn-join-dialog", "Cordn Groups & Coordinators")
                .open(true)
                .confirm_label(confirm_label)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |st, cx| {
                        match st.join_tab {
                            JoinTab::JoinLink => {
                                let link = st.join_link_input.read(cx).content.trim().to_owned();
                                if link.is_empty() {
                                    toast_error("Enter an invite link", None::<&str>, cx);
                                    return;
                                }
                                if !st.open_cordn_link(&link, cx) {
                                    toast_error(
                                        "Invalid Cordn invite link",
                                        Some("Expected a cordn1... code or a Cordn web link"),
                                        cx,
                                    );
                                    return;
                                }
                                st.join_link_input.update(cx, |i, cx| i.set_content("", cx));
                            }
                            JoinTab::CreateGroup => {
                                let name =
                                    st.create_group_name_input.read(cx).content.trim().to_owned();
                                let description =
                                    st.create_group_topic_input.read(cx).content.trim().to_owned();
                                if name.is_empty() {
                                    toast_error("Enter a group name", None::<&str>, cx);
                                    return;
                                }
                                st.cordn_cmd(
                                    CordnCommand::CreateGroup {
                                        name,
                                        description,
                                        coordinator: st.create_group_coordinator.clone(),
                                        voice: st.create_group_is_voice,
                                    },
                                    cx,
                                );
                                st.create_group_name_input
                                    .update(cx, |i, cx| i.set_content("", cx));
                                st.create_group_topic_input
                                    .update(cx, |i, cx| i.set_content("", cx));
                            }
                            JoinTab::NewDm => {
                                let target =
                                    st.new_dm_pubkey_input.read(cx).content.trim().to_owned();
                                if target.is_empty() {
                                    toast_error("Enter a recipient npub or pubkey", None::<&str>, cx);
                                    return;
                                }
                                st.cordn_cmd(
                                    CordnCommand::StartDm {
                                        target,
                                        coordinator: st.new_dm_coordinator.clone(),
                                    },
                                    cx,
                                );
                                st.new_dm_pubkey_input.update(cx, |i, cx| i.set_content("", cx));
                            }
                            JoinTab::AddCoordinator => {
                                let raw_input =
                                    st.add_coord_pubkey_input.read(cx).content.trim().to_owned();
                                let manual_label =
                                    st.add_coord_label_input.read(cx).content.trim().to_owned();
                                let relay =
                                    st.add_coord_relay_input.read(cx).content.trim().to_owned();
                                let Some((pubkey, mut relays, parsed_label)) =
                                    hushroom_core::cordn::links::parse_coordinator_target(
                                        &raw_input,
                                    )
                                else {
                                    toast_error(
                                        "Enter a valid coordinator cordn1, nprofile1, npub1, hex, or invite URL",
                                        None::<&str>,
                                        cx,
                                    );
                                    return;
                                };
                                if !relay.is_empty() && !relays.iter().any(|r| r == &relay) {
                                    relays.push(relay);
                                }
                                let label = if manual_label.is_empty() {
                                    parsed_label.unwrap_or_default()
                                } else {
                                    manual_label
                                };
                                st.cordn_cmd(
                                    CordnCommand::AddCoordinator {
                                        pubkey,
                                        label,
                                        relays,
                                        is_default: false,
                                    },
                                    cx,
                                );
                                st.add_coord_pubkey_input
                                    .update(cx, |i, cx| i.set_content("", cx));
                                st.add_coord_label_input
                                    .update(cx, |i, cx| i.set_content("", cx));
                                st.add_coord_relay_input
                                    .update(cx, |i, cx| i.set_content("", cx));
                            }
                        }
                        st.dispatch(Action::CloseJoin, cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CloseJoin, cx));
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| s.dispatch(Action::CloseJoin, cx));
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(segmented_tabs(
                            "join-dlg-tabs",
                            vec![
                                SegmentedTab::new("jt-join", "Join Link", tab_idx == 0),
                                SegmentedTab::new("jt-grp", "New Group", tab_idx == 1),
                                SegmentedTab::new("jt-dm", "New DM", tab_idx == 2),
                                SegmentedTab::new("jt-crd", "Coordinator", tab_idx == 3),
                            ],
                            &p,
                            move |idx, _, cx| {
                                st_tab.update(cx, |s, cx| {
                                    s.join_tab = match idx {
                                        0 => JoinTab::JoinLink,
                                        1 => JoinTab::CreateGroup,
                                        2 => JoinTab::NewDm,
                                        _ => JoinTab::AddCoordinator,
                                    };
                                    if s.join_tab == JoinTab::NewDm
                                        && s.people_directory_asked.is_none()
                                    {
                                        s.look_up_people_directory(cx);
                                    }
                                    cx.notify();
                                });
                            },
                        ))
                        .child(body),
                )
                .into_any_element(),
        );
    }

    // 3. Edit / Create Group Channel or Category Dialog
    if let Some(ref ch_dlg) = s.app.state.channel_dialog {
        let ch_name_in = s.channel_name_input.clone();
        let ch_topic_in = s.channel_topic_input.clone();
        let ch_icon_in = s.channel_icon_input.clone();
        let ch_picture_in = s.channel_picture_input.clone();
        let ask = ch_dlg.ask.clone();
        let kind = ch_dlg.kind;
        // A Cordn group's settings also hold an emoji and a picture. A
        // voice channel's icon is the word that makes it one, so there it
        // is neither shown nor changed.
        let group_edit = match &ask {
            ChannelAsk::Edit(room)
                if room.starts_with("staircase:") && !room.starts_with("staircase:folder:") =>
            {
                let voice = s
                    .app
                    .state
                    .cordn
                    .as_ref()
                    .and_then(|sc| sc.room_details.get(room))
                    .is_some_and(|d| d.is_voice());
                Some(voice)
            }
            _ => None,
        };
        let is_cat = kind == hushroom_core::chat::ChannelKind::Category
            || matches!(&ask, ChannelAsk::Edit(r) | ChannelAsk::Delete(r) if r.starts_with("staircase:folder:"));
        let (dlg_title, confirm_lbl) = match (&ask, is_cat) {
            (ChannelAsk::Create { .. }, true) => ("Create Category", "Create"),
            (ChannelAsk::Create { .. }, false) => ("Create Channel", "Create"),
            (ChannelAsk::Edit(_), true) => ("Rename Category", "Save"),
            (ChannelAsk::Edit(_), false) => ("Edit Group Channel", "Save Changes"),
            (ChannelAsk::Duplicate(_), _) => ("Duplicate Channel", "Duplicate"),
            (ChannelAsk::Delete(_), true) => ("Delete Category", "Delete"),
            (ChannelAsk::Delete(_), false) => ("Delete Channel", "Delete"),
        };
        let live_cats: Vec<(String, String)> = if !is_cat {
            s.app
                .state
                .cordn
                .as_ref()
                .map(|sc| {
                    sc.folders
                        .live_folders()
                        .into_iter()
                        .map(|f| (f.id.clone(), f.name.value.clone()))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();

        nodes.push(
            Dialog::new("channel-edit-dialog", dlg_title)
                .open(true)
                .confirm_label(confirm_lbl)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |st, cx| {
                        let name = st.channel_name_input.read(cx).content.trim().to_owned();
                        let description = st.channel_topic_input.read(cx).content.trim().to_owned();
                        if let ChannelAsk::Edit(room) = ask.clone()
                            && room.starts_with("staircase:")
                            && !room.starts_with("staircase:folder:")
                        {
                            let icon = st.channel_icon_input.read(cx).content.trim().to_owned();
                            let picture =
                                st.channel_picture_input.read(cx).content.trim().to_owned();
                            st.cordn_cmd(
                                CordnCommand::UpdateGroupMetadata {
                                    room: room.clone(),
                                    name: (!name.is_empty()).then_some(name),
                                    description: Some(description),
                                    icon: (group_edit == Some(false)).then_some(icon),
                                    picture: Some(picture),
                                },
                                cx,
                            );
                            if let Some(gid) = room.strip_prefix("staircase:") {
                                if let Some(snap) = st.app.state.cordn.as_ref() {
                                    let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
                                    let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                    let cur_cat = st.app.state.rooms.iter().find(|r| r.id == room).and_then(|r| {
                                        r.category_id.as_ref().map(|c| c.strip_prefix("staircase:folder:").unwrap_or(c).to_owned())
                                    });
                                    if cur_cat != st.channel_category_selected {
                                        let next = snap.folders.move_chat(gid, st.channel_category_selected.as_deref(), stamp, by);
                                        st.cordn_cmd(CordnCommand::SaveFolders { folders: next }, cx);
                                    }
                                }
                            }
                            st.channel_category_selected = None;
                        } else {
                            let settings = ChannelSettings {
                                name,
                                topic: description,
                                ..Default::default()
                            };
                            st.dispatch(Action::SaveChannel { kind, settings }, cx);
                        }
                        st.dispatch(Action::CloseChannelDialog, cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.channel_category_selected = None;
                        s.dispatch(Action::CloseChannelDialog, cx);
                    });
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| {
                            s.channel_category_selected = None;
                            s.dispatch(Action::CloseChannelDialog, cx);
                        });
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            Input::new("ch-dlg-name").state(&ch_name_in).placeholder(if is_cat {
                                "Category name"
                            } else {
                                "Channel name"
                            }),
                        )
                        .when(!is_cat, |d| {
                            d.child(
                                Input::new("ch-dlg-topic")
                                    .state(&ch_topic_in)
                                    .placeholder("Topic / description"),
                            )
                        })
                        .when_some(group_edit, |d, voice| {
                            let label = |text: &'static str| {
                                div().text_xs().text_color(p.muted).child(text)
                            };
                            d.when(!voice, |d| {
                                d.child(label("Icon: one emoji or letter")).child(
                                    Input::new("ch-dlg-icon")
                                        .state(&ch_icon_in)
                                        .placeholder("🪢"),
                                )
                            })
                            .child(label(
                                "Picture: a web address every member's app can fetch",
                            ))
                            .child(
                                Input::new("ch-dlg-picture")
                                    .state(&ch_picture_in)
                                    .placeholder("https://…"),
                            )
                        })
                        .when(!is_cat && !live_cats.is_empty(), |d| {
                            d.child(render_category_picker(
                                &live_cats,
                                s.channel_category_selected.as_deref(),
                                store,
                                &p,
                            ))
                        }),
                )
                .into_any_element(),
        );
    }

    // Mute Duration Dialog
    if let Some(ref mute_rid) = s.mute_dialog_room {
        let rid = mute_rid.clone();
        let room_name = s.app.state.rooms.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_else(|| "Channel".to_owned());
        let dlg_title = format!("Mute {room_name}");
        let cur_dur = *duration_state.read(cx);
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();
        let rid_confirm = rid.clone();

        let durations = [
            (900i64, "For 15 Minutes"),
            (3600i64, "For 1 Hour"),
            (28800i64, "For 8 Hours"),
            (86400i64, "For 24 Hours (1 Day)"),
            (604800i64, "For 7 Days"),
            (i64::MAX, "Until I turn it back on"),
        ];

        nodes.push(
            Dialog::new("mute-channel-dialog", dlg_title)
                .open(true)
                .confirm_label("Mute")
                .description("Choose how long to mute notification badges and sounds for this conversation:")
                .on_confirm(move |_, _, cx| {
                    let dur = cur_dur;
                    let rid = rid_confirm.clone();
                    let until = if dur == i64::MAX {
                        i64::MAX
                    } else {
                        (hushroom_core::clock::now_ms() / 1000) as i64 + dur
                    };
                    st_ok.update(cx, |st, cx| {
                        st.cordn_cmd(
                            CordnCommand::MuteChannelUntil {
                                room: rid,
                                until_seconds: until,
                            },
                            cx,
                        );
                        st.mute_dialog_room = None;
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |st, _| {
                        st.mute_dialog_room = None;
                    });
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |st, _| {
                            st.mute_dialog_room = None;
                        });
                    }
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .children(durations.into_iter().map(|(secs, label)| {
                            let is_selected = cur_dur == secs;
                            let dur_st = duration_state.clone();
                            Pressable::new(format!("mute-opt-{secs}"))
                                .p_2()
                                .rounded_md()
                                .bg(if is_selected { p.accent_soft } else { p.sunken })
                                .border_1()
                                .border_color(if is_selected { p.accent } else { p.line })
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(move |_, _, cx| {
                                    dur_st.update(cx, |v, cx| {
                                        *v = secs;
                                        cx.notify();
                                    });
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                        .text_color(if is_selected { p.accent } else { p.text })
                                        .child(label),
                                )
                                .when(is_selected, |d| {
                                    d.child(Icon::new(Lucide::Check).size(px(14.0)).color(p.accent))
                                })
                        }))
                )
                .into_any_element(),
        );
    }

    // 4. Create Poll Dialog
    if let Some(ref draft) = s.app.state.poll_draft {
        let q_in = s.poll_question_input.clone();
        let opt_inputs = s.poll_option_inputs.clone();
        let multiselect = draft.multiselect;
        let duration = draft.duration;
        let st_dur = store.clone();
        let st_q = store.clone();
        let st_m = store.clone();
        let st_post = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();

        nodes.push(
            Dialog::new("create-poll-dialog", "Create a Poll")
                .open(true)
                .confirm_label("Post Poll")
                .on_confirm(move |_, _, cx| {
                    st_post.update(cx, |s, cx| s.dispatch(Action::PostPoll, cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::ClosePollDraft, cx));
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| s.dispatch(Action::ClosePollDraft, cx));
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            Input::new("poll-q-input")
                                .state(&q_in)
                                .placeholder("Ask a question...")
                                .on_change(move |q, _, cx| {
                                    st_q.update(cx, |s, cx| {
                                        s.dispatch(Action::EditPoll(PollEdit::Question(q)), cx);
                                    });
                                }),
                        )
                        .children(opt_inputs.iter().take(4).enumerate().map(|(oix, inp)| {
                            let st_opt = store.clone();
                            Input::new(SharedString::from(format!("poll-opt-in-{oix}")))
                                .state(inp)
                                .placeholder(format!("Option {}", oix + 1))
                                .on_change(move |text, _, cx| {
                                    st_opt.update(cx, |s, cx| {
                                        if s.app
                                            .state
                                            .poll_draft
                                            .as_ref()
                                            .is_some_and(|pd| pd.answers.len() <= oix)
                                        {
                                            s.dispatch(Action::EditPoll(PollEdit::AddAnswer), cx);
                                        }
                                        s.dispatch(
                                            Action::EditPoll(PollEdit::Answer {
                                                index: oix,
                                                text,
                                            }),
                                            cx,
                                        );
                                    });
                                })
                        }))
                        // How long it takes votes, as cordn-web offers: its
                        // `endsAt`, or none when it never ends.
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.secondary)
                                        .child("Ends after"),
                                )
                                .child(segmented_tabs(
                                    "poll-duration",
                                    POLL_DURATION_LABELS
                                        .iter()
                                        .enumerate()
                                        .map(|(ix, label)| SegmentedTab {
                                            id: SharedString::from(format!("poll-dur-{ix}")),
                                            label: SharedString::from(*label),
                                            icon: None,
                                            count: None,
                                            active: ix == duration,
                                        })
                                        .collect(),
                                    &p,
                                    move |ix, _, cx| {
                                        st_dur.update(cx, |s, cx| {
                                            s.dispatch(Action::EditPoll(PollEdit::Duration(ix)), cx);
                                        });
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.secondary)
                                        .child("Allow multiple selections"),
                                )
                                .child(
                                    Switch::new("poll-multi-sw")
                                        .checked(multiselect)
                                        .on_checked_change(move |checked, _, cx| {
                                            st_m.update(cx, |s, cx| {
                                                s.dispatch(
                                                    Action::EditPoll(PollEdit::Multiselect(checked)),
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    // The calendar event form, and the question before one is cancelled.
    nodes.extend(crate::ui::views::calendar::dialogs(store, s, &p));

    // 5. Forward Message Dialog
    if let Some(ref fwd) = s.app.state.forwarding {
        let note_in = s.forward_note_input.clone();
        let fwd_filter_in = s.forward_filter_input.clone();
        let forward_scroll = s.forward_scroll.clone();
        let fwd_q = fwd_filter_in.read(cx).content.trim().to_ascii_lowercase();
        let targets: Vec<_> = s
            .app
            .state
            .forward_places()
            .into_iter()
            .filter(|r| fwd_q.is_empty() || r.name.to_ascii_lowercase().contains(&fwd_q))
            .map(|r| (r.id.clone(), r.name.clone(), fwd.chosen.contains(&r.id)))
            .collect();
        let target_len = targets.len();
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();
        let st_fwd_search = store.clone();
        let st_fwd_clear = store.clone();

        nodes.push(
            Dialog::new("forward-msg-dialog", "Forward Message")
                .open(true)
                .description(fwd.quote.clone())
                .confirm_label(format!("Forward ({})", fwd.chosen.len()))
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        let note = s.forward_note_input.read(cx).content.to_string();
                        s.dispatch(Action::Forward(note), cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CloseForward, cx));
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| s.dispatch(Action::CloseForward, cx));
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            SearchInput::new("forward-room-filter")
                                .state(&fwd_filter_in)
                                .with_control_size(ControlSize::Sm)
                                .placeholder("Filter destination rooms...")
                                .clearable(true)
                                .on_change(move |_, _, cx| {
                                    st_fwd_search.update(cx, |_, cx| cx.notify());
                                })
                                .on_clear(move |_, cx| {
                                    st_fwd_clear.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px((target_len as f32 * 36.0).clamp(72.0, 200.0)))
                                .flex()
                                .flex_col()
                                .child(
                                    SmoothScrollViewport::new(
                                        "forward-targets-scroll-vp",
                                        &forward_scroll,
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .pr_2()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .children(targets.into_iter().enumerate().map(
                                                |(tix, (tid, tname, chosen))| {
                                                    let st_ch = store.clone();
                                                    Pressable::new(SharedString::from(format!("fwd-tgt-{tix}")))
                                                        .role(Role::ListBoxOption)
                                                        .aria_label(tname.clone())
                                                        .selected(chosen)
                                                        .state_style(
                                                            StateStyle::new().selected(|s| {
                                                                s.bg(p.accent_soft)
                                                            }),
                                                        )
                                                        .w_full()
                                                        .px_2()
                                                        .py_1p5()
                                                        .rounded_md()
                                                        .bg(if chosen {
                                                            p.accent_soft
                                                        } else {
                                                            p.sunken
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .on_click(move |_, _, cx| {
                                                            st_ch.update(cx, |s, cx| {
                                                                s.dispatch(
                                                                    Action::ChooseForward(
                                                                        tid.clone(),
                                                                    ),
                                                                    cx,
                                                                );
                                                            });
                                                        })
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.text)
                                                                .child(tname),
                                                        )
                                                        .when(chosen, |d| {
                                                            d.child(
                                                                Icon::new(Lucide::Check)
                                                                    .size(px(14.0))
                                                                    .color(p.accent),
                                                            )
                                                        })
                                                },
                                            )),
                                    ),
                                ),
                        )
                        .child(
                            Input::new("fwd-note-in")
                                .state(&note_in)
                                .placeholder("Optional note..."),
                        ),
                )
                .into_any_element(),
        );
    }

    let prof_snap = s
        .app
        .state
        .profile
        .as_ref()
        .map(|pv| (pv.profile.clone(), s.app.state.pictures.clone()));
    let prof_groups = s.app.state.profile.as_ref().map(|pv| pv.groups.clone());
    let viewer_snap = s.app.state.viewer.as_ref().map(|v| {
        let msg = s.app.state.message(&v.item).cloned();
        (v.clone(), msg)
    });
    let (image_zoom, image_pan) = s
        .app
        .state
        .viewer
        .as_ref()
        .map(|v| s.image_view.shown(&v.item, v.index))
        .unwrap_or((100.0, gpui::Point::default()));
    let image_area = s.image_area.clone();
    let confirm_delete_open = s.app.state.confirm_delete.is_some();
    let confirm_end_poll_open = s.app.state.confirm_end_poll.is_some();
    let leave_snap = s.app.state.leave.clone();
    let confirm_sign_out = s.confirm_sign_out;
    // Asked over the chat, not over Settings, whose Key Packages page has
    // the same choice on it.
    #[cfg(feature = "cordn")]
    let key_package_question = s
        .app
        .state
        .cordn
        .as_ref()
        .filter(|_| !s.settings_open)
        .and_then(|snap| {
            crate::ui::views::settings::key_packages::question(
                &snap.coordinators,
                &s.key_package_answers,
            )
        });
    let confirm_set_aside = s.confirm_set_aside;
    // The coordinator being removed, with what goes with it.
    let removing_coordinator = s.confirm_remove_coordinator.as_ref().and_then(|pk| {
        s.app
            .state
            .cordn
            .as_ref()?
            .coordinators
            .iter()
            .find(|c| c.pubkey.eq_ignore_ascii_case(pk))
            .cloned()
    });
    let only_coordinator = s
        .app
        .state
        .cordn
        .as_ref()
        .is_some_and(|snap| snap.coordinators.len() < 2);
    let switch_voice = s.app.state.switch_voice.clone();
    let prof_is_self = prof_snap
        .as_ref()
        .is_some_and(|(prof, _)| s.app.state.is_cordn_self(&prof.id));
    let prof_dm_room = prof_snap.as_ref().and_then(|(prof, _)| {
        s.app
            .state
            .rooms
            .iter()
            .find(|r| r.direct && r.person.as_deref() == Some(prof.id.as_str()))
            .map(|r| r.id.clone())
    });
    let invite_dlg_snap = s.invite_dialog_room.as_ref().and_then(|rid| {
        let room = s.app.state.rooms.iter().find(|r| r.id == *rid)?;
        let q = s.invite_member_input.read(cx).content.trim().to_ascii_lowercase();
        let contacts: Vec<_> = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| {
                sc.contacts
                    .iter()
                    .filter(|c| {
                        q.is_empty()
                            || c.name.to_ascii_lowercase().contains(&q)
                            || c.detail.to_ascii_lowercase().contains(&q)
                            || c.id.to_ascii_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let link = s
            .app
            .state
            .cordn
            .as_ref()
            .and_then(|sc| shown_room_invite_link(sc, rid, &s.layout));
        Some((
            room.id.clone(),
            room.name.clone(),
            room.voice,
            room.direct,
            room.members,
            s.invite_member_input.clone(),
            s.invite_contacts_scroll.clone(),
            contacts,
            s.app.state.pictures.clone(),
            link,
        ))
    });
    let overview_dlg_snap = s.channel_overview_room.as_ref().and_then(|rid| {
        let room = s.app.state.rooms.iter().find(|r| r.id == *rid)?;
        let gid = room.id.strip_prefix("staircase:").unwrap_or(&room.id);
        let topic = s
            .app
            .state
            .cordn
            .as_ref()
            .and_then(|sc| {
                sc.room_descriptions
                    .get(&room.id)
                    .or_else(|| sc.room_descriptions.get(gid))
                    .cloned()
            })
            .unwrap_or_default();
        let is_cordn_group = room.id.starts_with("staircase:") && !room.id.starts_with("staircase:folder:");
        let live_cats_ov: Vec<(String, String)> = if is_cordn_group {
            s.app
                .state
                .cordn
                .as_ref()
                .map(|sc| {
                    sc.folders
                        .live_folders()
                        .into_iter()
                        .map(|f| (f.id.clone(), f.name.value.clone()))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let selected_cat = s.channel_category_selected.clone();
        Some((
            room.id.clone(),
            room.name.clone(),
            room.voice,
            room.encrypted,
            room.members,
            topic,
            is_cordn_group,
            live_cats_ov,
            selected_cat,
        ))
    });

    // 6. User Profile Card Modal
    if let Some((prof, pictures)) = prof_snap {
        let av_img = prof
            .avatar
            .as_deref()
            .and_then(|u| store.read(cx).images.get_or_queue(u, &pictures));
        let banner_img = prof
            .banner
            .as_deref()
            .and_then(|u| store.read(cx).images.get_or_queue(u, &pictures));
        let groups_view = (!prof_is_self).then(|| {
            profile_card::groups_in_common(
                prof_groups.as_ref().and_then(|g| g.as_deref()),
                store,
                store.read(cx),
                &p,
            )
        });
        let st_ok = store.clone();
        let st_call = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();
        let uid = prof.id.clone();
        let uid_call = prof.id.clone();
        let uid_copy = prof.id.clone();
        let prof_qr_open = *prof_qr_open_state.read(cx);
        let qr_toggle = prof_qr_open_state.clone();
        let dm_rid_call = prof_dm_room;

        nodes.push(
            Dialog::new("user-profile-dialog", "Profile")
                .w(px(profile_card::CARD_WIDTH))
                .max_w_full()
                .open(true)
                .description(short_id(&prof.handle))
                .confirm_label("Send 1-on-1 DM")
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.dispatch(Action::CloseProfile, cx);
                        s.cordn_cmd(
                            CordnCommand::StartDm {
                                target: uid.clone(),
                                coordinator: None,
                            },
                            cx,
                        );
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CloseProfile, cx));
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| s.dispatch(Action::CloseProfile, cx));
                    }
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .child(profile_card::banner(
                                    prof.banner.as_deref(),
                                    banner_img,
                                    &p,
                                ))
                                .child(
                                    div()
                                        .mt(px(-profile_card::AVATAR_OVERLAP))
                                        .px_2()
                                        .flex()
                                        .items_end()
                                        .justify_between()
                                        .gap_2()
                                        .child(render_avatar(
                                            av_img,
                                            &prof.name,
                                            profile_card::AVATAR_SIZE,
                                            None,
                                            prof.presence,
                                            p.panel,
                                            &p,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap_1p5()
                                                .when(!prof_is_self, |d| {
                                                    let dm_opt = dm_rid_call.clone();
                                                    let uid_c = uid_call.clone();
                                                    let st_c = st_call.clone();
                                                    d.child(
                                                        Button::new(
                                                            "prof-start-call",
                                                            "Start Voice Call",
                                                        )
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Default)
                                                        .icon(Lucide::Phone)
                                                        .on_click(move |_, _, cx| {
                                                            st_c.update(cx, |s, cx| {
                                                                s.dispatch(
                                                                    Action::CloseProfile,
                                                                    cx,
                                                                );
                                                                if let Some(ref rid) = dm_opt {
                                                                    s.dispatch(
                                                                        Action::SelectRoom(
                                                                            rid.clone(),
                                                                        ),
                                                                        cx,
                                                                    );
                                                                    s.dispatch(
                                                                        Action::RequestJoinVoice(
                                                                            rid.clone(),
                                                                        ),
                                                                        cx,
                                                                    );
                                                                } else {
                                                                    s.cordn_cmd(
                                                                        CordnCommand::StartDm {
                                                                            target: uid_c.clone(),
                                                                            coordinator: None,
                                                                        },
                                                                        cx,
                                                                    );
                                                                }
                                                            });
                                                        }),
                                                    )
                                                })
                                                .child(
                                                    Button::new("prof-copy-id", "Copy Pubkey")
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Secondary)
                                                        .icon(Lucide::Copy)
                                                        .on_click(move |_, _, cx| {
                                                            copy_with_toast(
                                                                "user pubkey",
                                                                uid_copy.clone(),
                                                                cx,
                                                            );
                                                        }),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            // One column: who they are, their nickname, their
                            // volume and their key, then the groups in common
                            // last, so a long list never pushes the rest down
                            // and the card opens at its top.
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_5()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(profile_card::name_and_address(
                                            &prof.name,
                                            prof.nip05.as_deref(),
                                            &p,
                                        ))
                                        .child(profile_card::about(&prof.bio, &p))
                                        .when(!prof_is_self, |d| {
                                            let target_pk = prof.id.clone();
                                            let st_petname = store.clone();
                                            let petname_in = s.petname_input.clone();
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .p_2p5()
                                                    .rounded_lg()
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
                                                            .child("Contact Nickname (Private Petname)"),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .child(
                                                                Input::new("prof-petname-in")
                                                                    .state(&petname_in)
                                                                    .placeholder("Set private nickname..."),
                                                            )
                                                            .child(
                                                                Button::new("prof-set-petname-btn", "Save")
                                                                    .size(ButtonSize::Xs)
                                                                    .variant(ButtonVariant::Secondary)
                                                                    .on_click(move |_, _, cx| {
                                                                        let val = petname_in.read(cx).content.trim().to_owned();
                                                                        st_petname.update(cx, |s, cx| {
                                                                            s.cordn_cmd(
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
                                        .when(!prof_is_self, |d| {
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .p_2p5()
                                                    .rounded_lg()
                                                    .bg(p.sunken)
                                                    .border_1()
                                                    .border_color(p.line)
                                                    .child(call_stage::render_volume_popover_content(
                                                        &prof.id,
                                                        &prof.name,
                                                        true,
                                                        store,
                                                        &p,
                                                    )),
                                            )
                                        })
                                        .when(!prof.id.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .when_some(
                                                                hushroom_core::cordn::encode_npub(&prof.id),
                                                                |row, npub| {
                                                                    let page = format!("https://nostr.at/{npub}");
                                                                    row.child(
                                                                        Button::new(
                                                                            "prof-open-nostr",
                                                                            "View Nostr Profile",
                                                                        )
                                                                        .size(ButtonSize::Xs)
                                                                        .variant(ButtonVariant::Ghost)
                                                                        .icon(Lucide::ExternalLink)
                                                                        .on_click(move |_, _, _| {
                                                                            crate::ui::browser::open(&page);
                                                                        }),
                                                                    )
                                                                },
                                                            )
                                                            .child(
                                                        Button::new(
                                                            "prof-toggle-qr",
                                                            if prof_qr_open {
                                                                "Hide Identity QR"
                                                            } else {
                                                                "Show Identity QR"
                                                            },
                                                        )
                                                        .size(ButtonSize::Xs)
                                                        .variant(ButtonVariant::Ghost)
                                                        .icon(Lucide::Shield)
                                                        .on_click(move |_, _, cx| {
                                                            qr_toggle.update(cx, |v, _| *v = !*v);
                                                        }),
                                                            ),
                                                    )
                                                    .when(prof_qr_open, |qd| {
                                                        qd.child(
                                                            div()
                                                                .w_full()
                                                                .py_2()
                                                                .flex()
                                                                .justify_center()
                                                                .child(QrCode::new(prof.id.clone()).size(136.0)),
                                                        )
                                                    }),
                                            )
                                        }),
                                )
                                .children(groups_view.map(|groups| div().w_full().child(groups))),
                        ),
                )
                .into_any_element(),
        );
    }

    // 7. Image Viewer Lightbox
    if let Some((viewer, Some(msg))) = viewer_snap {
        let mut slides: Vec<LightboxSlide> = Vec::new();
        // Each slide's attachment, and its picture's size once it has come.
        let mut shown: Vec<(usize, Option<gpui::Size<u32>>)> = Vec::new();
        let mut active_idx = 0usize;
        for (ix, att) in msg.attachments.iter().enumerate() {
            if !att.image {
                continue;
            }
            if ix == viewer.index {
                active_idx = slides.len();
            }
            let loaded = viewer.pictures.get(&ix).and_then(|res| res.as_ref());
            let failed = loaded.and_then(|res| res.as_ref().err().copied());
            let staged = loaded.and_then(|res| res.as_ref().ok()).and_then(|pic| {
                let image = store.clone().update(cx, |st, _| st.images.get_picture(pic))?;
                Some(image_view::Staged {
                    item: viewer.item.clone(),
                    index: ix,
                    image,
                    picture: gpui::size(pic.width, pic.height),
                    zoom: image_zoom,
                    pan: image_pan,
                    area: image_area.clone(),
                })
            });
            shown.push((ix, staged.as_ref().map(|staged| staged.picture)));
            let st_stage = store.clone();
            let slide = LightboxSlide::new(att.name.clone()).custom_preview(move |_, _| {
                match staged.clone() {
                    Some(staged) => image_view::stage(&st_stage, staged),
                    None => div()
                        .text_xs()
                        .child(failed.unwrap_or("Loading high-resolution image..."))
                        .into_any_element(),
                }
            });
            slides.push(slide);
        }

        if !slides.is_empty() {
            let st_close = store.clone();
            let st_zoom = store.clone();
            let st_step = store.clone();
            let (zoom_item, step_item) = (viewer.item.clone(), viewer.item.clone());
            let active = shown.get(active_idx).copied();
            nodes.push(
                Lightbox::new("media-lightbox")
                    .open(true)
                    .active_index(active_idx)
                    .zoom_percent(image_zoom.round() as u32)
                    .slides(slides)
                    .on_open_change(move |open, _, cx| {
                        if !open {
                            st_close.update(cx, |s, cx| s.dispatch(Action::CloseImage, cx));
                        }
                    })
                    .on_zoom_change(move |percent, _, cx| {
                        // The toolbar's buttons: about the middle.
                        let Some((index, Some(picture))) = active else {
                            return;
                        };
                        st_zoom.update(cx, |s, cx| {
                            let area = s.image_area.get();
                            s.image_view
                                .of(&zoom_item, index)
                                .zoom_to(percent as f32, None, picture, area);
                            cx.notify();
                        });
                    })
                    .on_navigate(move |slide, _, cx| {
                        let Some(&(index, _)) = shown.get(slide) else {
                            return;
                        };
                        let item = step_item.clone();
                        st_step.update(cx, |s, cx| {
                            s.dispatch(Action::ViewImage { item, index }, cx);
                        });
                    })
                    .into_any_element(),
            );
        }
    }

    // 8. AlertDialog Confirmations
    if confirm_delete_open {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-delete-msg", "Delete Message")
                .open(true)
                .description("Are you sure you want to delete this message?")
                .confirm_label("Delete")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.dispatch(Action::ConfirmDelete, cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CancelDelete, cx));
                })
                .into_any_element(),
        );
    }

    if confirm_end_poll_open {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-end-poll", "End Poll Now")
                .open(true)
                .description("Closing the poll locks votes and posts final results.")
                .confirm_label("End Poll")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.dispatch(Action::EndPoll, cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CancelEndPoll, cx));
                })
                .into_any_element(),
        );
    }

    if let Some(leave) = leave_snap {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-leave-group", format!("Leave {}", leave.name))
                .open(true)
                .description("You will stop receiving encrypted MLS updates from this group unless re-invited.")
                .confirm_label("Leave Group")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.dispatch(Action::Leave, cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| s.dispatch(Action::CloseLeave, cx));
                })
                .into_any_element(),
        );
    }

    #[cfg(feature = "cordn")]
    if confirm_set_aside {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-set-aside", "Set the Saved Account Aside?")
                .open(true)
                .description(
                    "Hushroom cannot open the account saved on this device. Setting it aside \
                     renames its folder, so that you can create an identity or restore a \
                     backup. Its groups and messages stay in that folder, and open again only \
                     if it is put back and its key returns.",
                )
                .confirm_label("Set Aside")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.set_account_aside(cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_set_aside = false;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }
    #[cfg(not(feature = "cordn"))]
    let _ = confirm_set_aside;

    if let Some(coordinator) = removing_coordinator {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let pk = coordinator.pubkey.clone();
        let label = if coordinator.label.trim().is_empty() {
            short_id(&coordinator.npub)
        } else {
            coordinator.label.clone()
        };
        let plural = |n: usize, one: &str, many: &str| {
            format!("{n} {}", if n == 1 { one } else { many })
        };
        let removal = coordinator.removal;
        let description = if only_coordinator {
            format!(
                "{label} is the only coordinator. Hushroom needs one to create groups and be \
                 invited, so add another before removing it."
            )
        } else {
            format!(
                "This removes {label} and deletes everything this device keeps for it: {}, \
                 {} kept for it and {}. The key packages this device published there are \
                 taken back, so nobody can invite you through it. The groups' messages stay \
                 on the coordinator for the other members, who are not affected. This can't \
                 be undone: to read those groups again, someone has to invite you.",
                plural(removal.groups, "group", "groups"),
                plural(removal.key_packages, "key package", "key packages"),
                plural(removal.invitations, "invitation", "invitations"),
            )
        };
        let dialog = AlertDialog::new("confirm-remove-coordinator", "Remove Coordinator?")
            .open(true)
            .description(description)
            .on_cancel(move |_, _, cx| {
                st_cancel.update(cx, |s, cx| {
                    s.confirm_remove_coordinator = None;
                    cx.notify();
                });
            });
        let dialog = if only_coordinator {
            dialog.confirm_label("OK").on_confirm({
                let st = st_ok.clone();
                move |_, _, cx| {
                    st.update(cx, |s, cx| {
                        s.confirm_remove_coordinator = None;
                        cx.notify();
                    });
                }
            })
        } else {
            dialog
                .confirm_label("Remove Coordinator")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.confirm_remove_coordinator = None;
                        s.cordn_cmd(CordnCommand::RemoveCoordinator { pubkey: pk.clone() }, cx);
                    });
                })
        };
        nodes.push(dialog.into_any_element());
    }

    #[cfg(feature = "cordn")]
    if let Some(question) = key_package_question {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        let (ask_ok, ask_cancel) = (question.clone(), question.clone());
        nodes.push(
            AlertDialog::new("key-package-elsewhere", "Key Package Found on Another Device")
                .open(true)
                .description(format!(
                    "Another device, or an earlier installation of Hushroom, already published \
                     the key package people on {} invite you with. Invitations made with it \
                     open there and not on this device. Using this device instead replaces \
                     it; invitations already sent may need to be sent again. You can change \
                     this later in Settings, under Key Packages.",
                    question.label
                ))
                .confirm_label("Use This Device")
                .cancel_label("Not Now")
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.key_package_answers.insert(ask_ok.key());
                        s.cordn_cmd(
                            CordnCommand::UseThisDeviceForInvitations {
                                coordinator: ask_ok.coordinator.clone(),
                            },
                            cx,
                        );
                        cx.notify();
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.key_package_answers.insert(ask_cancel.key());
                        s.cordn_cmd(
                            CordnCommand::LeaveKeyPackageElsewhere {
                                coordinator: ask_cancel.coordinator.clone(),
                                kp_ref: ask_cancel.kp_ref.clone(),
                            },
                            cx,
                        );
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }

    if confirm_sign_out {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-sign-out", "Sign Out of Hushroom")
                .open(true)
                .description("Your local encrypted store will remain until removed or replaced on next login.")
                .confirm_label("Sign Out")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.confirm_sign_out = false;
                        s.settings_open = false;
                        s.dispatch(Action::Logout, cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_sign_out = false;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }

    if let Some(target_name) = switch_voice {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new(
                "switch-voice-dialog",
                format!("Switch to {target_name}?"),
            )
            .open(true)
            .description(
                "You are already connected to another voice channel. Switching will move your active call there.",
            )
            .confirm_label("Switch Channel")
            .on_confirm(move |_, _, cx| {
                st_ok.update(cx, |s, cx| s.dispatch(Action::ConfirmVoiceSwitch, cx));
            })
            .on_cancel(move |_, _, cx| {
                st_cancel.update(cx, |s, cx| s.dispatch(Action::CancelVoiceSwitch, cx));
            })
            .into_any_element(),
        );
    }

    // 9. Universal Channel Invite Dialog (from sidebar hover buttons & call bar Invite button)
    if let Some((
        inv_rid,
        inv_rname,
        inv_is_voice,
        inv_is_direct,
        inv_members,
        inv_in,
        inv_scroll,
        inv_contacts,
        inv_pics,
        inv_link,
    )) = invite_dlg_snap
    {
        let st_done = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();
        let st_change = store.clone();
        let st_submit = store.clone();
        let st_send = store.clone();
        let st_cp_link = store.clone();
        let st_cp_code = store.clone();
        let rid_submit = inv_rid.clone();
        let rid_send = inv_rid.clone();
        let rid_cp_link = inv_rid.clone();
        let rid_cp_code = inv_rid.clone();
        let contact_count = inv_contacts.len();

        let contact_rows: Vec<gpui::AnyElement> = inv_contacts
            .into_iter()
            .enumerate()
            .map(|(cix, contact)| {
                let st_i = store.clone();
                let rid_i = inv_rid.clone();
                let target_pk = contact.id.clone();
                let av = contact
                    .avatar
                    .as_deref()
                    .and_then(|u| store.read(cx).images.get_or_queue(u, &inv_pics));
                div()
                    .id(SharedString::from(format!("uni-inv-c-{cix}")))
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |st| st.bg(p.hover))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(render_avatar(av, &contact.name, 26.0, None, None, p.panel, &p))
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
                                    .child(contact.name),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(contact.detail),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("uni-inv-send-{cix}")), "Invite")
                            .size(ButtonSize::Xs)
                            .on_click(move |_, _, cx| {
                                st_i.update(cx, |st, cx| {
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
                                            room: rid_i.clone(),
                                            targets: vec![target_pk.clone()],
                                        },
                                        cx,
                                    );
                                    toast_info(
                                        "Sending invitation...",
                                        Some("Fetching KeyPackage & posting MLS Welcome"),
                                        cx,
                                    );
                                });
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        let dialog_title = if inv_is_voice {
            format!("Invite to Voice · {inv_rname}")
        } else {
            format!("Invite to #{inv_rname}")
        };

        nodes.push(
            Dialog::new("universal-channel-invite-dialog", dialog_title)
                .open(true)
                .description(if inv_is_direct && inv_members == 2 {
                    "Inviting a 3rd member promotes this 2-party DM into a Coordinator Group."
                } else {
                    "Invite known contacts by pubkey or share a Cordn invite link."
                })
                .confirm_label("Done")
                .on_confirm(move |_, _, cx| {
                    st_done.update(cx, |s, cx| {
                        s.invite_dialog_room = None;
                        cx.notify();
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.invite_dialog_room = None;
                        cx.notify();
                    });
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| {
                            s.invite_dialog_room = None;
                            cx.notify();
                        });
                    }
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new("universal-invite-pubkey")
                                            .state(&inv_in)
                                            .placeholder("npub1..., nprofile1..., or hex pubkey")
                                            .on_change(move |_, _, cx| {
                                                st_change.update(cx, |_, cx| cx.notify());
                                            })
                                            .on_submit(move |_, _, cx| {
                                                submit_universal_invite(&st_submit, &rid_submit, cx);
                                            }),
                                    ),
                                )
                                .child(
                                    Button::new("universal-invite-send-btn", "Send Invite")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Default)
                                        .icon(Lucide::UserPlus)
                                        .on_click(move |_, _, cx| {
                                            submit_universal_invite(&st_send, &rid_send, cx);
                                        }),
                                ),
                        )
                        .when(contact_count > 0, |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .h(px((contact_count as f32 * 40.0).clamp(60.0, 170.0)))
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.line)
                                    .bg(p.sunken)
                                    .p_1()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        SmoothScrollViewport::new(
                                            "uni-inv-contacts-vp",
                                            &inv_scroll,
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .children(contact_rows),
                                        ),
                                    ),
                            )
                        })
                        .when_some(inv_link, |d, lnk| {
                            d.child(
                                div()
                                    .w_full()
                                    .p_2p5()
                                    .rounded_lg()
                                    .bg(p.sunken)
                                    .border_1()
                                    .border_color(p.line)
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1p5()
                                    .child(QrCode::new(lnk).size(136.0))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.muted)
                                            .child("Scan with a Cordn app or Hushroom"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div().flex_1().child(
                                        Button::new("uni-inv-copy-link", invite_copy_label(store.read(cx).layout.invite_link_style, &store.read(cx).layout.invite_link_custom))
                                            .size(ButtonSize::Sm)
                                            .variant(ButtonVariant::Secondary)
                                            .icon(Lucide::Link)
                                            .full_width(true)
                                            .on_click(move |_, _, cx| {
                                                st_cp_link.update(cx, |st, cx| {
                                                    st.copy_cordn_invite(
                                                        rid_cp_link.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                                )
                                .child(
                                    div().flex_1().child(
                                        Button::new("uni-inv-copy-code", "Copy cordn1 Code")
                                            .size(ButtonSize::Sm)
                                            .variant(ButtonVariant::Ghost)
                                            .icon(Lucide::Copy)
                                            .full_width(true)
                                            .on_click(move |_, _, cx| {
                                                st_cp_code.update(cx, |st, cx| {
                                                    st.copy_cordn_invite(
                                                        rid_cp_code.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    // 10. Channel Overview / Info Dialog (when clicking Edit Channel on non-admin or read-only channels)
    if let Some((
        ov_rid,
        ov_name,
        ov_voice,
        ov_encrypted,
        ov_members,
        ov_topic,
        is_cordn_group,
        live_cats_ov,
        selected_cat,
    )) = overview_dlg_snap
    {
        let st_done = store.clone();
        let st_cancel = store.clone();
        let st_open = store.clone();
        let st_sec = store.clone();
        let st_leave = store.clone();
        // the id as Cordn knows it, without the app's own `staircase:` key prefix
        let rid_copy = hushroom_core::application::network_id(&ov_rid).to_owned();
        let rid_done = ov_rid.clone();
        let rid_sec = ov_rid.clone();
        let rid_leave = ov_rid.clone();

        nodes.push(
            Dialog::new("channel-overview-dialog", format!("Channel Info · {ov_name}"))
                .open(true)
                .description(if ov_topic.trim().is_empty() {
                    "Encrypted Cordn MLS group channel details and controls.".to_owned()
                } else {
                    ov_topic
                })
                .confirm_label("Done")
                .on_confirm(move |_, _, cx| {
                    st_done.update(cx, |s, cx| {
                        if let Some(gid) = rid_done.strip_prefix("staircase:") {
                            if let Some(snap) = s.app.state.cordn.as_ref() {
                                let stamp = (hushroom_core::clock::now_ms() / 1000) as i64;
                                let by = snap.pubkey_hex.get(..8).unwrap_or("hushroom");
                                let cur_cat = s.app.state.rooms.iter().find(|r| r.id == rid_done).and_then(|r| {
                                    r.category_id.as_ref().map(|c| c.strip_prefix("staircase:folder:").unwrap_or(c).to_owned())
                                });
                                if cur_cat != s.channel_category_selected {
                                    let next = snap.folders.move_chat(gid, s.channel_category_selected.as_deref(), stamp, by);
                                    s.cordn_cmd(CordnCommand::SaveFolders { folders: next }, cx);
                                }
                            }
                        }
                        s.channel_category_selected = None;
                        s.channel_overview_room = None;
                        cx.notify();
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.channel_category_selected = None;
                        s.channel_overview_room = None;
                        cx.notify();
                    });
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| {
                            s.channel_category_selected = None;
                            s.channel_overview_room = None;
                            cx.notify();
                        });
                    }
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .w_full()
                                .rounded_lg()
                                .bg(p.sunken)
                                .border_1()
                                .border_color(p.line)
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(dialog_kv_row(
                                    "Channel Type",
                                    if ov_voice {
                                        "Voice & Video Channel (Hushwire LiveKit)"
                                    } else {
                                        "Text Channel"
                                    },
                                    &p,
                                ))
                                .child(dialog_kv_row(
                                    "Encryption",
                                    if ov_encrypted {
                                        "MLS RFC 9420 + NIP-59"
                                    } else {
                                        "Standard"
                                    },
                                    &p,
                                ))
                                .child(dialog_kv_row("Members", format!("{ov_members}"), &p))
                                .child(dialog_kv_row(
                                    "Room ID",
                                    short_id(hushroom_core::application::network_id(&ov_rid)),
                                    &p,
                                )),
                        )
                        .when(is_cordn_group && !live_cats_ov.is_empty(), |d| {
                            d.child(render_category_picker(
                                &live_cats_ov,
                                selected_cat.as_deref(),
                                store,
                                &p,
                            ))
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("ov-copy-id-btn", "Copy ID")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .icon(Lucide::Copy)
                                        .on_click(move |_, _, cx| {
                                            copy_with_toast("room id", rid_copy.clone(), cx);
                                        }),
                                )
                                .child(
                                    Button::new("ov-sec-btn", "Security & QR")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .icon(Lucide::Shield)
                                        .on_click(move |_, _, cx| {
                                            st_sec.update(cx, |st, cx| {
                                                st.channel_category_selected = None;
                                                st.channel_overview_room = None;
                                                if st.app.state.selected.as_deref()
                                                    != Some(rid_sec.as_str())
                                                {
                                                    st.dispatch(
                                                        Action::SelectRoom(rid_sec.clone()),
                                                        cx,
                                                    );
                                                }
                                                st.open_security_modal(cx);
                                            });
                                        }),
                                )
                                .child(div().flex_1())
                                .child(
                                    Button::new("ov-leave-btn", "Leave Channel")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Destructive)
                                        .icon(Lucide::LogOut)
                                        .on_click(move |_, _, cx| {
                                            st_leave.update(cx, |st, cx| {
                                                st.channel_category_selected = None;
                                                st.channel_overview_room = None;
                                                st.dispatch(
                                                    Action::AskLeaveGroup(rid_leave.clone()),
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    div().children(nodes).into_any_element()
}

fn render_category_picker(
    cats: &[(String, String)],
    selected_cat: Option<&str>,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let is_none_selected = selected_cat.is_none();
    let st_none = store.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child("Category / Folder"),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Pressable::new("cat-opt-none")
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(if is_none_selected { p.accent_soft } else { p.sunken })
                        .border_1()
                        .border_color(if is_none_selected { p.accent } else { p.line })
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_, _, cx| {
                            st_none.update(cx, |st, cx| {
                                st.channel_category_selected = None;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if is_none_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_none_selected { p.accent } else { p.text })
                                .child("None (Uncategorized)"),
                        )
                        .when(is_none_selected, |d| {
                            d.child(Icon::new(Lucide::Check).size(px(14.0)).color(p.accent))
                        }),
                )
                .children(cats.iter().map(|(fid, fname)| {
                    let is_selected = selected_cat == Some(fid.as_str());
                    let st_cat = store.clone();
                    let fid_str = fid.clone();
                    Pressable::new(format!("cat-opt-{fid}"))
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(if is_selected { p.accent_soft } else { p.sunken })
                        .border_1()
                        .border_color(if is_selected { p.accent } else { p.line })
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_, _, cx| {
                            let fid_val = fid_str.clone();
                            st_cat.update(cx, |st, cx| {
                                st.channel_category_selected = Some(fid_val);
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(Icon::new(Lucide::Folder).size(px(14.0)).color(
                                    if is_selected { p.accent } else { p.muted },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if is_selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if is_selected { p.accent } else { p.text })
                                        .child(fname.clone()),
                                ),
                        )
                        .when(is_selected, |d| {
                            d.child(Icon::new(Lucide::Check).size(px(14.0)).color(p.accent))
                        })
                })),
        )
        .into_any_element()
}

/// Advanced coordinator picker shared by the New Group and New DM tabs of the
/// unified join dialog: a collapsed disclosure that expands into an "Automatic"
/// (default coordinator) row plus one row per configured coordinator. The
/// setter fn pointers write the caller's per-tab store fields so both tabs can
/// hold independent selections.
fn coordinator_disclosure(
    id_prefix: &str,
    show: bool,
    selected: Option<&str>,
    coordinators: &[hushroom_core::cordn_chat::CordnCoordinator],
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    set_selected: fn(&mut HushroomStore, Option<String>),
    set_show: fn(&mut HushroomStore, bool),
) -> gpui::AnyElement {
    let sel_label = selected.and_then(|pk| {
        coordinators.iter().find(|c| c.pubkey == pk).map(|c| {
            if c.label.is_empty() { short_id(&c.npub) } else { c.label.clone() }
        })
    });
    let toggle_label = match sel_label {
        Some(lbl) => format!("Advanced — coordinator: {lbl}"),
        None => "Advanced — coordinator".to_string(),
    };
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    {
        let sel = selected.is_none();
        let st_row = store.clone();
        rows.push(
            Pressable::new(SharedString::from(format!("{id_prefix}-coord-auto")))
                .role(Role::Button)
                .aria_label("Automatic — default coordinator")
                .w_full()
                .px_2()
                .py_1p5()
                .rounded_md()
                .bg(p.sunken)
                .flex()
                .items_center()
                .justify_between()
                .on_click(move |_, _, cx| {
                    st_row.update(cx, |st, cx| {
                        set_selected(st, None);
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if sel { FontWeight::BOLD } else { FontWeight::MEDIUM })
                                .text_color(if sel { p.accent } else { p.text })
                                .child("Automatic"),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child("Uses your default coordinator"),
                        ),
                )
                .when(sel, |d| {
                    d.child(Icon::new(Lucide::Check).size(px(12.0)).color(p.accent))
                })
                .into_any_element(),
        );
    }
    for (cix, c) in coordinators.iter().enumerate() {
        let sel = selected == Some(c.pubkey.as_str());
        let st_row = store.clone();
        let pk = c.pubkey.clone();
        let name = if c.label.is_empty() { short_id(&c.npub) } else { c.label.clone() };
        rows.push(
            Pressable::new(SharedString::from(format!("{id_prefix}-coord-{cix}")))
                .role(Role::Button)
                .aria_label(name.clone())
                .w_full()
                .px_2()
                .py_1p5()
                .rounded_md()
                .bg(p.sunken)
                .flex()
                .items_center()
                .justify_between()
                .on_click(move |_, _, cx| {
                    st_row.update(cx, |st, cx| {
                        set_selected(st, Some(pk.clone()));
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if sel { FontWeight::BOLD } else { FontWeight::MEDIUM })
                                .text_color(if sel { p.accent } else { p.text })
                                .child(name),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.muted)
                                .child(format!(
                                    "{} · {} relay(s){}",
                                    short_id(&c.npub),
                                    c.relays.len(),
                                    if c.is_default { " · default" } else { "" }
                                )),
                        ),
                )
                .when(sel, |d| {
                    d.child(Icon::new(Lucide::Check).size(px(12.0)).color(p.accent))
                })
                .into_any_element(),
        );
    }
    let st_adv = store.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            Pressable::new(SharedString::from(format!("{id_prefix}-adv-toggle")))
                .role(Role::Button)
                .aria_label("Toggle advanced options")
                .w_full()
                .px_2()
                .py_1p5()
                .rounded_md()
                .flex()
                .items_center()
                .gap_1p5()
                .on_click(move |_, _, cx| {
                    st_adv.update(cx, |st, cx| {
                        set_show(st, !show);
                        cx.notify();
                    });
                })
                .child(
                    Icon::new(if show { Lucide::ChevronDown } else { Lucide::ChevronRight })
                        .size(px(12.0))
                        .color(p.muted),
                )
                .child(div().text_xs().text_color(p.muted).child(toggle_label)),
        )
        .when(show, |d| {
            d.child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(p.line)
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(rows),
            )
        })
        .into_any_element()
}

fn submit_universal_invite(store: &Entity<HushroomStore>, rid: &str, cx: &mut App) {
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
        st.invite_member_input
            .update(cx, |i, cx| i.set_content("", cx));
        toast_info(
            "Sending invitation...",
            Some("Fetching KeyPackage & posting MLS Welcome"),
            cx,
        );
    });
}

fn dialog_kv_row(
    label: &'static str,
    val: impl Into<SharedString>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    div()
        .w_full()
        .px_3()
        .py_2()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .border_b_1()
        .border_color(p.line)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(label),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .truncate()
                .child(val.into()),
        )
        .into_any_element()
}

/// Expanded pop-out viewer for the active inline chat video, with scrubbable
/// progress bar, play/pause, mute, and Esc / click-outside dismissal.
pub fn render_video_popout(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let (vid, title) = {
        let s = store.read(cx);
        if !s.video_popout_open {
            return div().into_any_element();
        }
        let Some(vid) = s.app.state.video.clone() else {
            return div().into_any_element();
        };
        let title = s
            .app
            .state
            .messages
            .iter()
            .find(|m| m.item == vid.item)
            .and_then(|m| m.attachments.get(vid.index))
            .map(|a| a.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Video".to_owned());
        (vid, title)
    };

    let p = cx.global::<HushroomPalette>().clone();
    let vp = resolve_viewport(window, cx);
    let modal_w = (vp.width_px * 0.88).clamp(520.0, 1440.0);
    let modal_h = (vp.height_px * 0.84).clamp(340.0, 920.0);

    let (frame_img, pos_ms) = vid
        .frames
        .as_ref()
        .map(|frames| {
            store
                .read(cx)
                .images
                .get_video_file_frame_timed("message-video", frames)
        })
        .unwrap_or((None, 0));

    let playing = vid.playing;
    let st_backdrop = store.clone();
    let st_toggle = store.clone();
    let st_collapse = store.clone();
    let st_stop = store.clone();

    let stage_body: gpui::AnyElement = match (frame_img, vid.error.clone()) {
        (Some(ri), _) => div()
            .id("video-popout-surface")
            .size_full()
            .relative()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                st_toggle.update(cx, |s, cx| {
                    s.dispatch(
                        Action::Video(if playing {
                            hushroom_core::chat::VideoCommand::Pause
                        } else {
                            hushroom_core::chat::VideoCommand::Play
                        }),
                        cx,
                    );
                });
            })
            // Drawn into the stage as it is: an `img` took a tall video's
            // shape for its box and was cut off (see `image_view::contained`).
            .child(image_view::contained(ri))
            .into_any_element(),
        (None, Some(error)) => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .child(div().text_sm().text_color(p.muted).child(error))
            .into_any_element(),
        (None, None) => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(if vid.loading { "Loading video..." } else { "Opening..." }),
            )
            .into_any_element(),
    };

    div()
        .id("video-popout-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(gpui::black().opacity(0.86))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            st_backdrop.update(cx, |s, cx| s.set_video_popout(false, cx));
        })
        .child(
            div()
                .id("video-popout-shell")
                .w(px(modal_w))
                .h(px(modal_h))
                .rounded_xl()
                .overflow_hidden()
                .border_1()
                .border_color(gpui::white().opacity(0.14))
                .bg(gpui::black())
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
                        .py_2()
                        .bg(gpui::black().opacity(0.82))
                        .border_b_1()
                        .border_color(gpui::white().opacity(0.1))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Button::new("video-popout-return", "Return to chat (Esc)")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .icon(Lucide::Minimize2)
                                        .on_click(move |_, _, cx| {
                                            st_collapse
                                                .update(cx, |s, cx| s.set_video_popout(false, cx));
                                        }),
                                )
                                .child(
                                    Button::new("video-popout-close", "Stop")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Ghost)
                                        .icon(Lucide::X)
                                        .on_click(move |_, _, cx| {
                                            st_stop.update(cx, |s, cx| {
                                                s.video_popout_open = false;
                                                s.dispatch(
                                                    Action::Video(
                                                        hushroom_core::chat::VideoCommand::Stop,
                                                    ),
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .overflow_hidden()
                        .child(stage_body),
                )
                .child(render_video_controls_bar(
                    store,
                    "vid-popout",
                    &vid,
                    pos_ms,
                    true,
                    &p,
                )),
        )
        .into_any_element()
}
