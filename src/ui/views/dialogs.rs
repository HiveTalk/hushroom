//! Modal dialogs: Quick Switcher, Unified Cordn Join / Create / DM / Coordinator
//! dialog, Edit Group Channel dialog, Create Poll dialog, Forward Message dialog,
//! User Profile card modal, Image Lightbox, and AlertDialog confirmations.

use kit::base::{StateStyle, resolve_viewport};
use kit::icons::{Icon, Lucide};
use kit::primitives::{ControlSize, ModalLayout, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::text::Input;
use kit::ui::{
    AlertDialog, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Dialog,
    Kbd, ModalShell, Pressable, QrCode, SearchInput, Switch, toast_error,
    toast_info,
};
use gpui::{rems, 
    App, Entity, FontWeight, MouseButton, Role, SharedString, Window, div,
    prelude::*, px,
};
use hushroom_core::{
    application::{Action, ChannelAsk, POLL_DURATION_LABELS, Place, PollEdit},
    chat::{ChannelSettings, CordnCommand},
};

gpui::actions!(
    hushroom_switcher,
    [SwitcherUp, SwitcherDown, SwitcherLeft, SwitcherRight, SwitcherSubmit]
);

struct SwitcherBindingsInitialized;
impl gpui::Global for SwitcherBindingsInitialized {}

/// Registers the quick switcher's keybindings, higher than the input's own
/// in `HushroomQuickSwitcher > AnthosInput`, as the composer's are: up and
/// down walk the results, left and right the filter tabs, Enter opens what
/// is walked to. Left and right move the caret in the input nowhere else,
/// the dialog's stops being the tabs themselves.
pub fn ensure_switcher_keybindings(cx: &mut App) {
    kit::text::ensure_input_keybindings(cx);
    if cx.has_global::<SwitcherBindingsInitialized>() {
        return;
    }
    cx.set_global(SwitcherBindingsInitialized);
    let overrides = crate::ui::in_app_keys::overrides_of(cx);
    let mut bindings = Vec::new();
    for def in crate::ui::in_app_keys::DEFS
        .iter()
        .filter(|def| def.family == crate::ui::in_app_keys::Family::Switcher)
    {
        bindings.extend(crate::ui::in_app_keys::register_initial(cx, def, &overrides, || {
            switcher_action(def.id).expect("switcher actions cover the switcher family")
        }));
    }
    cx.bind_keys(bindings);
}

/// The gpui action a switcher-family shortcut dispatches, for the
/// data-driven registration and for live rebinding in settings.
pub(crate) fn switcher_action(id: &str) -> Option<Box<dyn gpui::Action>> {
    Some(match id {
        "switcher_up" => Box::new(SwitcherUp),
        "switcher_down" => Box::new(SwitcherDown),
        "switcher_left" => Box::new(SwitcherLeft),
        "switcher_right" => Box::new(SwitcherRight),
        "switcher_submit" => Box::new(SwitcherSubmit),
        _ => return None,
    })
}

/// The filter `steps` tabs along from the current one: right is one along,
/// left one back.
fn switcher_filter_stepped(filter: SwitcherFilter, forward: bool) -> SwitcherFilter {
    use SwitcherFilter::*;
    let order = [All, DirectMessages, Channels, Coordinators];
    let at = order.iter().position(|f| *f == filter).unwrap_or(0);
    let next = if forward {
        (at + 1) % order.len()
    } else {
        (at + order.len() - 1) % order.len()
    };
    order[next]
}

use crate::ui::{
    image_view,
    store::{JoinTab, RoomInviteMode, SwitcherFilter, HushroomStore, shown_room_invite_link},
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
    let room_details_id_shown = window.use_keyed_state("room-details-id-shown", cx, |_, _| false);
    let room_details_whole_banner =
        window.use_keyed_state("room-details-whole-banner", cx, |_, _| false);
    // However the group details dialog closed, its group ID is hidden again
    // and its picture back to a banner.
    if store.read(cx).room_details_open.is_none() {
        if *room_details_id_shown.read(cx) {
            room_details_id_shown.update(cx, |shown, _| *shown = false);
        }
        if *room_details_whole_banner.read(cx) {
            room_details_whole_banner.update(cx, |whole, _| *whole = false);
        }
    }
    // The modal's layer pulls focus onto its own trap on the opening frame,
    // after any focus the opener set; putting it back here, a render later,
    // is what keeps the caret in the quick switcher's search box. The layer
    // only pulls once, so this does not fight the person: whatever they click
    // inside the dialog still takes the click, and the caret returning is the
    // type-to-filter dialog doing its one job.
    if store.read(cx).app.state.switcher.is_some() {
        let (switcher_fh, switcher_focused) = {
            let inp = store.read(cx).switcher_input.read(cx);
            (inp.focus_handle.clone(), inp.focus_handle.is_focused(window))
        };
        if !switcher_focused {
            window.focus(&switcher_fh, cx);
        }
    }
    let s = store.read(cx);
    let is_narrow = resolve_viewport(window, cx).width_px < 720.0;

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
                .rounded(p.scaled_radius(rems(0.5)))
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
                        .rounded(p.scaled_radius(rems(0.375)))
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
        let st_close_btn = store.clone();
        let narrow_qs = f32::from(window.viewport_size().width) < 520.0;
        let st_up = store.clone();
        let st_down = store.clone();
        let st_left = store.clone();
        let st_right = store.clone();
        let st_submit = store.clone();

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
                        .key_context("HushroomQuickSwitcher")
                        .on_action(move |_: &SwitcherUp, _, cx| {
                            if total_places > 0 {
                                st_up.update(cx, |s, cx| {
                                    s.switcher_selected_idx = if s.switcher_selected_idx == 0 {
                                        total_places - 1
                                    } else {
                                        s.switcher_selected_idx - 1
                                    };
                                    cx.notify();
                                });
                            }
                        })
                        .on_action(move |_: &SwitcherDown, _, cx| {
                            if total_places > 0 {
                                st_down.update(cx, |s, cx| {
                                    s.switcher_selected_idx =
                                        (s.switcher_selected_idx + 1) % total_places;
                                    cx.notify();
                                });
                            }
                        })
                        // Left and right walk the filter tabs; the caret
                        // keeps no move of its own since these arrows are
                        // the dialog's whole horizontal wheel.
                        .on_action(move |_: &SwitcherLeft, _, cx| {
                            st_left.update(cx, |s, cx| {
                                s.switcher_filter = switcher_filter_stepped(s.switcher_filter, false);
                                s.switcher_selected_idx = 0;
                                cx.notify();
                            });
                        })
                        .on_action(move |_: &SwitcherRight, _, cx| {
                            st_right.update(cx, |s, cx| {
                                s.switcher_filter = switcher_filter_stepped(s.switcher_filter, true);
                                s.switcher_selected_idx = 0;
                                cx.notify();
                            });
                        })
                        .on_action(move |_: &SwitcherSubmit, _, cx| {
                            let ids = place_ids_for_keys.clone();
                            st_submit.update(cx, |s, cx| {
                                if let Some(id) = ids.get(s.switcher_selected_idx) {
                                    s.dispatch(Action::SwitchTo(id.clone()), cx);
                                }
                            });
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
                                            .placeholder(if narrow_qs {
                                                "Jump to DM, channel, or server..."
                                            } else {
                                                "Jump to DM (@), Channel (#), or Coordinator (*)..."
                                            })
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
                                .child(if cfg!(target_os = "android") {
                                    Button::new("qs-close-btn", "")
                                        .icon(Lucide::X)
                                        .variant(ButtonVariant::Ghost)
                                        .size(ButtonSize::Sm)
                                        .on_click(move |_, _, cx| {
                                            st_close_btn.update(cx, |s, cx| {
                                                s.dispatch(Action::CloseSwitcher, cx);
                                            });
                                        })
                                        .into_any_element()
                                } else {
                                    Kbd::new("Esc").into_any_element()
                                }),
                        )
                        .child(segmented_tabs(
                            "qs-filter-tabs",
                            if narrow_qs {
                                vec![
                                    SegmentedTab::new("qsf-all", "All", filter_idx == 0),
                                    SegmentedTab::new("qsf-dm", "DMs", filter_idx == 1),
                                    SegmentedTab::new("qsf-ch", "Channels", filter_idx == 2),
                                    SegmentedTab::new("qsf-co", "Servers", filter_idx == 3),
                                ]
                            } else {
                                vec![
                                    SegmentedTab::new("qsf-all", "All", filter_idx == 0),
                                    SegmentedTab::new("qsf-dm", "DMs", filter_idx == 1)
                                        .icon(Lucide::AtSign),
                                    SegmentedTab::new("qsf-ch", "Channels", filter_idx == 2)
                                        .icon(Lucide::Hash),
                                    SegmentedTab::new("qsf-co", "Coordinators", filter_idx == 3)
                                        .icon(Lucide::Server),
                                ]
                            },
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

    // 1a. Group details, from the room's name in the chat header.
    if let Some(rid) = s.room_details_open.clone() {
        nodes.extend(crate::ui::views::group_details::render_dialog(
            store,
            &rid,
            &room_details_id_shown,
            &room_details_whole_banner,
            &p,
            cx,
        ));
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
                        .rounded(p.scaled_radius(rems(0.5)))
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
                    .rounded(p.scaled_radius(rems(0.5)))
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
        let cg_icon = s.create_group_icon_input.clone();
        let cg_image = s.create_group_image_input.clone();
        let cg_search = s.create_group_member_search.clone();
        let dm_pk = s.new_dm_pubkey_input.clone();
        let ac_pk = s.add_coord_pubkey_input.clone();
        let ac_label = s.add_coord_label_input.clone();
        let ac_relay = s.add_coord_relay_input.clone();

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
                // Two columns: the group's settings and admins beside the
                // people to invite.
                let settings = div()
                    .when(is_narrow, |d| d.w_full())
                    .when(!is_narrow, |d| d.w(px(340.0)).flex_none())
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("Start a private group and invite people from your contacts."),
                    )
                    .child(segmented_tabs(
                        "create-group-type-tabs",
                        vec![
                            SegmentedTab::new("cgt-text", "# Text", !is_voice_group),
                            SegmentedTab::new("cgt-voice", "🔊 Voice & Video", is_voice_group),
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
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            // A voice channel's icon is its marker.
                            .when(!is_voice_group, |d| {
                                d.child(
                                    div().w(px(96.0)).flex_none().child(
                                        Input::new("dlg-cg-icon")
                                            .state(&cg_icon)
                                            .placeholder("Icon 🪢"),
                                    ),
                                )
                            })
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new("dlg-cg-image")
                                        .state(&cg_image)
                                        .placeholder("Image https://…"),
                                ),
                            ),
                    )
                    .child(
                        Input::new("dlg-cg-topic")
                            .state(&cg_topic)
                            .placeholder("Optional topic or description"),
                    )
                    .child(coordinator_disclosure(
                        "group",
                        s.create_group_show_advanced,
                        s.create_group_coordinator.as_deref(),
                        &coordinators,
                        store,
                        &p,
                        |st: &mut HushroomStore, v: Option<String>| {
                            st.create_group_coordinator = v
                        },
                        |st: &mut HushroomStore, v: bool| {
                            st.create_group_show_advanced = v
                        },
                    ))
                    .child(people_directory::render_admin_picker(s, store, &p));
                let members = div()
                    .when(is_narrow, |d| d.w_full())
                    .when(!is_narrow, |d| d.flex_1())
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Input::new("dlg-cg-members")
                            .state(&cg_search)
                            .placeholder("Search people, or paste npub1… / hex key")
                            .on_change({
                                let st = store.clone();
                                move |q, _, cx| {
                                    st.update(cx, |st, cx| {
                                        st.dispatch(Action::SearchPeople(q), cx);
                                        st.check_people_directory(cx);
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(people_directory::render_people_directory(s, store, true, &p, cx))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child("People without a package on the group’s coordinator get a private join link when reachable. If not, share the group link; accepting it publishes their package and requests to join."),
                    );
                div()
                    .w_full()
                    .min_w_0()
                    .when(is_narrow, |d| d.flex_col().gap_4())
                    .when(!is_narrow, |d| {
                        d.flex().items_start().gap_5()
                    })
                    .child(settings)
                    .child(members)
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
                        .child("Search by name, or paste an npub or hex key. Pick someone below, or Start DM with the key you pasted."),
                )
                .child(
                    Input::new("dlg-dm-target")
                        .state(&dm_pk)
                        .placeholder("Search, or paste npub1… / hex key")
                        .on_change({
                            let st = store.clone();
                            move |q, _, cx| {
                                st.update(cx, |st, cx| {
                                    st.dispatch(Action::SearchPeople(q), cx);
                                    st.check_people_directory(cx);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .child(people_directory::render_people_directory(s, store, true, &p, cx))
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
                // Create Group lays its settings beside its members.
                .when(jtab == JoinTab::CreateGroup && !is_narrow, |d| d.w(px(900.0)))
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
                                let icon =
                                    st.create_group_icon_input.read(cx).content.trim().to_owned();
                                let picture =
                                    st.create_group_image_input.read(cx).content.trim().to_owned();
                                if !picture.is_empty() && !picture.starts_with("https://") {
                                    toast_error(
                                        "The image needs an https:// address",
                                        None::<&str>,
                                        cx,
                                    );
                                    return;
                                }
                                let members = st.create_group_members.clone();
                                let admins: Vec<String> = st
                                    .create_group_admins
                                    .iter()
                                    .filter(|a| members.contains(a))
                                    .cloned()
                                    .collect();
                                let adding = members.len();
                                st.cordn_cmd(
                                    CordnCommand::CreateGroup {
                                        name,
                                        description,
                                        coordinator: st.create_group_hosting(),
                                        voice: st.create_group_is_voice,
                                        icon: (!icon.is_empty()).then_some(icon),
                                        picture: (!picture.is_empty()).then_some(picture),
                                        members,
                                        admins,
                                    },
                                    cx,
                                );
                                if adding > 0 {
                                    toast_info(
                                        "Creating group...",
                                        Some(format!(
                                            "Adding {adding} {} once it's made",
                                            if adding == 1 { "person" } else { "people" }
                                        )),
                                        cx,
                                    );
                                }
                                for input in [
                                    &st.create_group_name_input,
                                    &st.create_group_topic_input,
                                    &st.create_group_icon_input,
                                    &st.create_group_image_input,
                                    &st.create_group_member_search,
                                ] {
                                    input.update(cx, |i, cx| i.set_content("", cx));
                                }
                                st.create_group_members.clear();
                                st.create_group_admins.clear();
                            }
                            JoinTab::NewDm => {
                                let typed =
                                    st.new_dm_pubkey_input.read(cx).content.trim().to_owned();
                                let pick = st.people_directory_pick(cx);
                                let is_key = hushroom_core::cordn_chat::is_user_target(&typed);
                                let (target, coordinator) = match pick {
                                    // A coordinator picked under Advanced wins
                                    // over the one the directory found.
                                    Some((pk, on)) => {
                                        (pk, st.new_dm_coordinator.clone().or(Some(on)))
                                    }
                                    None if is_key => (typed, st.new_dm_coordinator.clone()),
                                    None => {
                                        toast_error(
                                            if typed.is_empty() {
                                                "Pick someone, or paste an npub"
                                            } else {
                                                "Pick someone from the list, or paste their npub"
                                            },
                                            None::<&str>,
                                            cx,
                                        );
                                        return;
                                    }
                                };
                                st.cordn_cmd(
                                    CordnCommand::StartDm {
                                        target,
                                        coordinator,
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
                                    let place = match s.join_tab {
                                        JoinTab::NewDm => {
                                            Some(people_directory::DirectoryPlace::NewDm)
                                        }
                                        JoinTab::CreateGroup => {
                                            Some(people_directory::DirectoryPlace::CreateGroup)
                                        }
                                        _ => None,
                                    };
                                    if let Some(place) = place {
                                        // The same people, shown for the tab now open.
                                        if s.people_directory_asked.is_none() {
                                            s.look_up_people_directory(place, cx);
                                        } else {
                                            if s.people_directory_place != place {
                                                s.people_directory_coordinator = None;
                                            }
                                            s.people_directory_place = place;
                                            s.check_people_directory(cx);
                                        }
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
        // A DM is renamed here too; with its name cleared it is named after
        // the other person again.
        let is_dm = matches!(&ask, ChannelAsk::Edit(r)
            if s.app.state.rooms.iter().any(|room| room.id == *r && room.direct));
        let (dlg_title, confirm_lbl) = match (&ask, is_cat) {
            (ChannelAsk::Create { .. }, true) => ("Create Category", "Create"),
            (ChannelAsk::Create { .. }, false) => ("Create Channel", "Create"),
            (ChannelAsk::Edit(_), true) => ("Rename Category", "Save"),
            (ChannelAsk::Edit(_), false) if is_dm => ("Rename Conversation", "Save"),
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
                                    name: (!name.is_empty() || is_dm).then_some(name),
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
                            } else if is_dm {
                                "Empty: named after them"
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
                        .when(!is_cat && !is_dm && !live_cats.is_empty(), |d| {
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
                                .rounded(p.scaled_radius(rems(0.375)))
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
                                                        .rounded(p.scaled_radius(rems(0.375)))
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
    // The larger copy the viewer held leaves the GPU atlas with it, at a
    // frame asked for now, so an idle window lets it go too.
    let sharp_now = s
        .app
        .state
        .viewer
        .as_ref()
        .and_then(|v| v.sharp.as_ref()?.picture.as_ref())
        .and_then(|pic| crate::ui::images::shown_image(pic));
    let sharp_was = s.image_sharp.replace(sharp_now.clone());
    if let Some(was) = sharp_was
        && !sharp_now
            .as_ref()
            .is_some_and(|now| std::sync::Arc::ptr_eq(now, &was))
    {
        s.images.retire(was);
        window.request_animation_frame();
    }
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
    // Without sync, the package may be another device's of this account,
    // which linking would bring here (Cordn multi-device 11.5).
    #[cfg(feature = "cordn")]
    let key_package_unlinked = s
        .app
        .state
        .cordn
        .as_ref()
        .is_some_and(|snap| !snap.multi_device_enabled);
    // Shown once a stop, over the chat, and not over another question.
    #[cfg(feature = "cordn")]
    let sync_stopped = s
        .app
        .state
        .cordn
        .as_ref()
        .filter(|_| key_package_question.is_none())
        .and_then(|snap| {
            crate::ui::views::settings::account::sync_stopped_to_show(
                snap.multi_device_stopped_unshown,
                s.sync_stopped_seen,
                s.settings_open,
            )
        });
    let confirm_set_aside = s.confirm_set_aside.clone();
    let confirm_switch_account = s.confirm_switch_account.clone();
    #[cfg(feature = "cordn")]
    let set_aside_display_name = confirm_set_aside.as_ref().and_then(|pk| {
        s.saved_accounts()
            .iter()
            .find(|account| account.pubkey.eq_ignore_ascii_case(pk))
            .and_then(|account| account.name.clone())
    });
    let confirm_new_pairing_code = s.confirm_new_pairing_code;
    let confirm_unlink_device = s.confirm_unlink_device;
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
    let prof_dm_coordinator = s
        .app
        .state
        .selected_room()
        .and_then(|room| {
            s.app
                .state
                .cordn
                .as_ref()?
                .room_details
                .get(&room.id)
        })
        .map(|details| details.coordinator.clone());
    let invite_dlg_snap = s.invite_dialog_room.as_ref().and_then(|(rid, mode)| {
        let room = s.app.state.rooms.iter().find(|r| r.id == *rid)?;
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
            link,
            *mode == RoomInviteMode::Link,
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
        let st_open = store.clone();
        let uid = prof.id.clone();
        let uid_call = prof.id.clone();
        let uid_copy = prof.id.clone();
        let prof_qr_open = *prof_qr_open_state.read(cx);
        let qr_toggle = prof_qr_open_state.clone();
        let dm_rid_call = prof_dm_room;
        let dm_coordinator_confirm = prof_dm_coordinator.clone();
        let dm_coordinator_call = prof_dm_coordinator.clone();

        nodes.push(
            ModalShell::new("user-profile-dialog")
                .open(true)
                .layout(ModalLayout::Centered)
                .priority(90)
                .width(px(profile_card::CARD_WIDTH))
                .max_w_full()
                .title("Profile")
                .description(short_id(&prof.handle))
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
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("prof-confirm", "Send 1-on-1 DM")
                                        .variant(ButtonVariant::Default)
                                        .on_click(move |_, _, cx| {
                                            let coordinator = dm_coordinator_confirm.clone();
                                            st_ok.update(cx, |s, cx| {
                                                s.dispatch(Action::CloseProfile, cx);
                                                s.cordn_cmd(
                                                    CordnCommand::StartDm {
                                                        target: uid.clone(),
                                                        coordinator,
                                                    },
                                                    cx,
                                                );
                                            });
                                        }),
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
                                                    .rounded(p.scaled_radius(rems(0.5)))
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
                                                                    let st_fetch = store.clone();
                                                                    let target_fetch = prof.id.clone();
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
                                                                    .child(
                                                                        Button::new(
                                                                            "prof-fetch-nostr",
                                                                            "Fetch from nostr.at",
                                                                        )
                                                                        .size(ButtonSize::Xs)
                                                                        .variant(ButtonVariant::Ghost)
                                                                        .icon(Lucide::RefreshCw)
                                                                        .on_click(move |_, _, cx| {
                                                                            st_fetch.update(cx, |s, cx| {
                                                                                s.cordn_cmd(
                                                                                    CordnCommand::FetchWebProfile {
                                                                                        pubkey: target_fetch.clone(),
                                                                                    },
                                                                                    cx,
                                                                                );
                                                                            });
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
                                        })
                                        .child(
                                            div()
                                                .w_full()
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
                                                                            coordinator: dm_coordinator_call.clone(),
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
                                )
                                .children(groups_view.map(|groups| div().w_full().child(groups))),
                        ),
                )
                .into_any_element(),
        );
    }

    // 7. Image viewer, over the whole window. Drawn closed as well, so that
    // it gives focus back when it closes.
    let shown = viewer_snap.and_then(|(viewer, msg)| {
        let msg = msg?;
        let mut slides = Vec::new();
        let mut active = 0usize;
        for (ix, att) in msg.attachments.iter().enumerate() {
            if !att.image {
                continue;
            }
            if ix == viewer.index {
                active = slides.len();
            }
            let loaded = viewer.pictures.get(&ix).and_then(|res| res.as_ref());
            let failed = loaded.and_then(|res| res.as_ref().err().copied());
            // Fetched each time it is drawn: the image cache swaps an
            // animation's frames in.
            let staged = loaded.and_then(|res| res.as_ref().ok()).and_then(|pic| {
                // In front, a still picture can be decoded again larger; the
                // larger copy, once here, is drawn in its place.
                let front = ix == viewer.index && pic.animation.is_none();
                let sharp = viewer.sharp.as_ref().filter(|sharp| front && sharp.index == ix);
                let shown = sharp.and_then(|sharp| sharp.picture.as_ref()).unwrap_or(pic);
                // The larger copy is its own image already, made as it was
                // decoded; it stays out of the cache and its budget. Without
                // one, the copy at viewing size is drawn.
                let image = match crate::ui::images::shown_image(shown) {
                    Some(image) => image,
                    None => store.clone().update(cx, |st, _| st.images.get_picture(pic))?,
                };
                let sharpen = front.then(|| image_view::Sharpen {
                    original: sent_long_side(att.dimensions, pic),
                    asked: sharp.map_or(0, |sharp| sharp.side.max(sharp.asked)),
                });
                Some(image_view::Staged {
                    item: viewer.item.clone(),
                    index: ix,
                    image,
                    picture: gpui::size(pic.width, pic.height),
                    sharpen,
                    zoom: image_zoom,
                    pan: image_pan,
                    area: image_area.clone(),
                })
            });
            slides.push(image_view::Slide {
                index: ix,
                name: att.name.clone(),
                picture: staged.ok_or(failed.unwrap_or("Loading high-resolution image...")),
            });
        }
        (!slides.is_empty()).then(|| image_view::Shown {
            item: viewer.item.clone(),
            slides,
            active,
            zoom: image_zoom,
            pan: image_pan,
        })
    });
    nodes.push(image_view::viewer(store, shown));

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
    if confirm_set_aside.is_some() {
        let set_aside_name = set_aside_display_name
            .clone()
            .unwrap_or_else(|| "this account".to_owned());
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-set-aside", "Set the Saved Account Aside?")
                .open(true)
                .description(format!(
                    "Hushroom cannot open {set_aside_name}. Setting it aside \
                     renames its folder in the data folder — nothing is deleted — so that \
                     you can create an identity or restore a backup. Its groups and \
                     messages stay in that folder, and open again only if it is put back \
                     and its key returns."
                ))
                .confirm_label("Set Aside")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| s.set_account_aside(cx));
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_set_aside = None;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }
    #[cfg(not(feature = "cordn"))]
    let _ = confirm_set_aside;

    #[cfg(feature = "cordn")]
    if let Some(switch_to) = &confirm_switch_account {
        let next = switch_to.clone();
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-account-switch", "Leave the call and switch identities?")
                .open(true)
                .description(
                    "A call is in progress. Switching identities ends it on this device; \
                     you can rejoin from the other account.",
                )
                .confirm_label("Switch Identity")
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.confirm_switch_account = None;
                        s.dispatch(Action::SwitchAccount(next.clone()), cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_switch_account = None;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }
    #[cfg(not(feature = "cordn"))]
    let _ = confirm_switch_account;

    #[cfg(feature = "cordn")]
    if confirm_new_pairing_code {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-new-pairing-code", "Make a New Pairing Code?")
                .open(true)
                .description(crate::ui::views::settings::account::NEW_PAIRING_CODE_NOTICE)
                .confirm_label("Make New Code")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.confirm_new_pairing_code = false;
                        s.cordn_cmd(CordnCommand::RotatePairingCode, cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_new_pairing_code = false;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }
    #[cfg(not(feature = "cordn"))]
    let _ = confirm_new_pairing_code;

    #[cfg(feature = "cordn")]
    if confirm_unlink_device {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new("confirm-unlink-device", "Unlink This Device?")
                .open(true)
                .description(crate::ui::views::settings::account::UNLINK_DEVICE_NOTICE)
                .confirm_label("Unlink This Device")
                .destructive(true)
                .on_confirm(move |_, _, cx| {
                    st_ok.update(cx, |s, cx| {
                        s.confirm_unlink_device = false;
                        s.cordn_cmd(CordnCommand::UnlinkMultiDevice, cx);
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.confirm_unlink_device = false;
                        cx.notify();
                    });
                })
                .into_any_element(),
        );
    }
    #[cfg(not(feature = "cordn"))]
    let _ = confirm_unlink_device;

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
        let st_link = store.clone();
        let (ask_ok, ask_cancel) = (question.clone(), question.clone());
        let link = key_package_unlinked.then(|| {
            div().flex().flex_col().gap_1p5().child(
                div()
                    .text_sm()
                    .child("If it is your other device, link the two instead: this device then opens the same invitations."),
            ).child(
                div().child(
                    Button::new("key-package-link", "Link This Device")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            st_link.update(cx, |s, cx| {
                                s.open_settings(crate::ui::store::SettingsSection::Account, cx);
                                cx.notify();
                            });
                        }),
                ),
            )
        });
        let dialog = AlertDialog::new("key-package-elsewhere", "Key Package Found on Another Device")
                .open(true)
                .description(format!(
                    "Another device, or an earlier installation of Hushroom, already published \
                     the key package people on {} invite you with. Invitations made with it \
                     open there and not on this device. Using this device instead replaces \
                     it; invitations already sent may need to be sent again. You can change \
                     this later in Settings, under Key Packages.",
                    question.label
                ));
        let dialog = match link {
            Some(link) => dialog.child(link),
            None => dialog,
        };
        nodes.push(
            dialog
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

    #[cfg(feature = "cordn")]
    if let Some(at) = sync_stopped {
        let st_ok = store.clone();
        let st_cancel = store.clone();
        nodes.push(
            AlertDialog::new(
                "sync-stopped",
                crate::ui::views::settings::account::SYNC_STOPPED_NOTICE.0,
            )
            .open(true)
            .description(crate::ui::views::settings::account::SYNC_STOPPED_ONCE)
            .confirm_label("Open Settings")
            .cancel_label("Not Now")
            .on_confirm(move |_, _, cx| {
                st_ok.update(cx, |s, cx| {
                    s.sync_stopped_seen = Some(at);
                    s.cordn_cmd(CordnCommand::SyncStoppedShown, cx);
                    s.open_settings(crate::ui::store::SettingsSection::Account, cx);
                    cx.notify();
                });
            })
            .on_cancel(move |_, _, cx| {
                st_cancel.update(cx, |s, cx| {
                    s.sync_stopped_seen = Some(at);
                    s.cordn_cmd(CordnCommand::SyncStoppedShown, cx);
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
                .description("Hushroom will withdraw this device's temporary invite packages until you resume. Your local encrypted store stays in its own folder on this device.")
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

    // 9. Room invitations: share by link or choose people, depending on the entry point.
    if let Some((
        inv_rid,
        inv_rname,
        inv_is_voice,
        inv_is_direct,
        inv_members,
        inv_in,
        inv_link,
        link_only,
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
        let dialog_title = if inv_is_voice {
            format!("Invite to Voice · {inv_rname}")
        } else {
            format!("Invite to #{inv_rname}")
        };

        nodes.push(
            Dialog::new("universal-channel-invite-dialog", dialog_title)
                .open(true)
                .description(if link_only {
                    "Scan the QR code or copy the invite link to share this channel."
                } else if inv_is_direct && inv_members == 2 {
                    "Inviting a 3rd member promotes this 2-party DM into a Coordinator Group."
                } else {
                    "Invite someone on this group's coordinator, by key, or with a Cordn invite link."
                })
                .confirm_label("Done")
                .on_confirm(move |_, _, cx| {
                    st_done.update(cx, |s, cx| {
                        s.invite_dialog_room = None;
                        s.forget_people_directory();
                        cx.notify();
                    });
                })
                .on_cancel(move |_, _, cx| {
                    st_cancel.update(cx, |s, cx| {
                        s.invite_dialog_room = None;
                        s.forget_people_directory();
                        cx.notify();
                    });
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        st_open.update(cx, |s, cx| {
                            s.invite_dialog_room = None;
                            s.forget_people_directory();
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
                        .when(!link_only, |d| {
                            let st_change = st_change.clone();
                            let st_submit = st_submit.clone();
                            let rid_submit = rid_submit.clone();
                            let st_send = st_send.clone();
                            let rid_send = rid_send.clone();
                            d.child(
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
                                                .on_change(move |q, _, cx| {
                                                    st_change.update(cx, |st, cx| {
                                                        st.dispatch(Action::SearchPeople(q), cx);
                                                        st.check_people_directory(cx);
                                                        cx.notify();
                                                    });
                                                })
                                                .on_submit(move |_, _, cx| {
                                                    submit_universal_invite(
                                                        &st_submit,
                                                        &rid_submit,
                                                        cx,
                                                    );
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
                            .child(people_directory::render_people_directory(
                                store.read(cx),
                                store,
                                true,
                                &p,
                                cx,
                            ))
                        })
                        .when_some(inv_link, |d, lnk| {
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
                                .rounded(p.scaled_radius(rems(0.5)))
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
                        .rounded(p.scaled_radius(rems(0.375)))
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
                        .rounded(p.scaled_radius(rems(0.375)))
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
                .rounded(p.scaled_radius(rems(0.375)))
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
                .rounded(p.scaled_radius(rems(0.375)))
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
                .rounded(p.scaled_radius(rems(0.375)))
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
                    .rounded(p.scaled_radius(rems(0.375)))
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
            Some("A private join link is used if a direct invite isn’t available."),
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
                .rounded(p.scaled_radius(rems(0.75)))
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

/// The long side of a picture as it was sent, for the viewer to decode it
/// again no larger: what its message says, when that is more than its copy
/// at viewing size has; `None` when its copy was made smaller and the
/// message doesn't say; its copy's own when that is the picture whole.
fn sent_long_side(
    dimensions: Option<(u32, u32)>,
    pic: &hushroom_core::chat::Picture,
) -> Option<u32> {
    use hushroom_core::chat::{VIEW_HEIGHT, VIEW_WIDTH};
    let held = pic.width.max(pic.height);
    match dimensions.map(|(w, h)| w.max(h)) {
        Some(sent) if sent > held => Some(sent),
        // Fitted to the viewing size, so it was larger.
        _ if pic.width + 1 >= VIEW_WIDTH || pic.height + 1 >= VIEW_HEIGHT => None,
        _ => Some(held),
    }
}
