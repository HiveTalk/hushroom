//! Floating Inbox Popout (toggled from WindowBar):
//! - `Unreads` tab
//! - `Mentions` tab
//! - `Invites` tab: incoming Cordn group welcomes (`AcceptWelcome` / `DeclineWelcome`) AND
//!   admin Join Requests (`ApproveJoinRequest` / `DeclineJoinRequest`) + manual `Poll Inbox` refresh.

use kit::icons::{Icon, Lucide};
use kit::primitives::Side;
use kit::scroll::SmoothScrollViewport;
use kit::ui::{Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Text};
use gpui::{rems, 
    App, Entity, FontWeight, MouseButton, SharedString, Window, anchored, deferred, div, point,
    prelude::*, px,
};
use hushroom_core::{application::Action, chat::CordnCommand};

use crate::ui::{
    store::{InboxTab, HushroomStore},
    theme::HushroomPalette,
    views::common::{SegmentedTab, icon_btn, segmented_tabs, short_id, unread_pill},
};

gpui::actions!(
    hushroom_inbox,
    [InboxUp, InboxDown, InboxLeft, InboxRight, InboxSubmit]
);

struct InboxBindingsInitialized;
impl gpui::Global for InboxBindingsInitialized {}

/// Keyed focus state owned by the open inbox popout and dropped on close.
struct InboxKeys {
    focus: gpui::FocusHandle,
    claimed: std::cell::Cell<bool>,
}

/// Registers the inbox's keybindings in the popout's `HushroomInbox` context.
pub fn ensure_inbox_keybindings(cx: &mut App) {
    if cx.has_global::<InboxBindingsInitialized>() {
        return;
    }
    cx.set_global(InboxBindingsInitialized);
    let overrides = crate::ui::in_app_keys::overrides_of(cx);
    let mut bindings = Vec::new();
    for def in crate::ui::in_app_keys::DEFS
        .iter()
        .filter(|def| def.family == crate::ui::in_app_keys::Family::Inbox)
    {
        bindings.extend(crate::ui::in_app_keys::register_initial(cx, def, &overrides, || {
            inbox_action(def.id).expect("inbox actions cover the inbox family")
        }));
    }
    cx.bind_keys(bindings);
}

/// The gpui action an inbox-family shortcut dispatches, for initial
/// registration and live rebinding in settings.
pub(crate) fn inbox_action(id: &str) -> Option<Box<dyn gpui::Action>> {
    Some(match id {
        "inbox_up" => Box::new(InboxUp),
        "inbox_down" => Box::new(InboxDown),
        "inbox_left" => Box::new(InboxLeft),
        "inbox_right" => Box::new(InboxRight),
        "inbox_submit" => Box::new(InboxSubmit),
        _ => return None,
    })
}

pub fn render_inbox_popout(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (
        scroll_state,
        tab,
        unread_rooms,
        mention_rooms,
        welcomes,
        join_requests,
        sent_join_requests,
        answered_join_requests,
        rooms,
        raw_selected_idx,
    ) = {
        let s = store.read(cx);
        if !s.inbox_open {
            return div().into_any_element();
        }
        let unread_rooms: Vec<_> = s
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.unread_badge())
            .cloned()
            .collect();
        let mention_rooms: Vec<_> = s
            .app
            .state
            .rooms
            .iter()
            .filter(|r| r.mention_badge())
            .cloned()
            .collect();
        let (welcomes, join_requests, sent_join_requests, answered_join_requests) = s
            .app
            .state
            .cordn
            .as_ref()
            .map(|sc| {
                (
                    sc.welcomes.clone(),
                    sc.join_requests.clone(),
                    sc.sent_join_requests.clone(),
                    sc.answered_join_requests,
                )
            })
            .unwrap_or_default();
        // The rooms a welcome can collide with: keyed by a group's id
        // alone, one group on two coordinators is the same room twice, which
        // this client does not support — welcome_collision weighs both.
        let rooms = s.app.state.rooms.clone();
        (
            s.inbox_scroll.clone(),
            s.inbox_tab,
            unread_rooms,
            mention_rooms,
            welcomes,
            join_requests,
            sent_join_requests,
            answered_join_requests,
            rooms,
            s.inbox_selected_idx,
        )
    };

    let row_count = match tab {
        InboxTab::Unreads => unread_rooms.len(),
        InboxTab::Mentions => mention_rooms.len(),
        InboxTab::Invites => {
            usize::from(answered_join_requests >= 2)
                + welcomes.len()
                + join_requests.len()
                + sent_join_requests.len()
        }
    };
    let selected_idx = raw_selected_idx.min(row_count.saturating_sub(1));

    let st_poll = store.clone();
    let st_close = store.clone();
    let st_tab = store.clone();
    let st_backdrop = store.clone();
    let st_up = store.clone();
    let st_down = store.clone();
    let st_left = store.clone();
    let st_right = store.clone();
    let st_submit = store.clone();

    let unread_count = unread_rooms.len() as u64;
    let mention_count = mention_rooms.len() as u64;
    let invite_count = (welcomes.len() + join_requests.len() + sent_join_requests.len()) as u64;

    let tab_idx = match tab {
        InboxTab::Unreads => 0,
        InboxTab::Mentions => 1,
        InboxTab::Invites => 2,
    };

    let body: gpui::AnyElement = match tab {
        InboxTab::Unreads => {
            if unread_rooms.is_empty() {
                empty_note("All caught up! No unread messages.", &p)
            } else {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(unread_rooms.into_iter().enumerate().map(|(ix, r)| {
                        let st_o = store.clone();
                        let st_m = store.clone();
                        let id_o = r.id.clone();
                        let id_m = r.id.clone();
                        let direct = r.direct;
                        div()
                            .w_full()
                            .p_2p5()
                            .rounded(p.scaled_radius(rems(0.5)))
                            // A direct chat's row stands out: the unread
                            // notice in the window bar is for it.
                            .bg(if ix == selected_idx {
                                p.active
                            } else if direct {
                                p.accent_soft
                            } else {
                                p.sunken
                            })
                            .border_1()
                            .border_color(if ix == selected_idx || direct { p.accent } else { p.line })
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
                                    .child(unread_pill(r.unread, false, &p))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .truncate()
                                            .child(r.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(SharedString::from(format!("inb-open-{ix}")), "Open")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Secondary)
                                            .on_click(move |_, _, cx| {
                                                st_o.update(cx, |s, cx| {
                                                    s.inbox_open = false;
                                                    s.dispatch(Action::Open(id_o.clone()), cx);
                                                });
                                            }),
                                    )
                                    .child(icon_btn(
                                        SharedString::from(format!("inb-mr-{ix}")),
                                        Lucide::Check,
                                        "Mark Read",
                                        false,
                                        Side::Left,
                                        &p,
                                        move |_, cx| {
                                            st_m.update(cx, |s, cx| {
                                                s.dispatch(Action::MarkRead(id_m.clone()), cx);
                                            });
                                        },
                                    )),
                            )
                    }))
                    .into_any_element()
            }
        }

        InboxTab::Mentions => {
            if mention_rooms.is_empty() {
                empty_note("No unread mentions right now.", &p)
            } else {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(mention_rooms.into_iter().enumerate().map(|(ix, r)| {
                        let st_o = store.clone();
                        let id_o = r.id.clone();
                        div()
                            .w_full()
                            .p_2p5()
                            .rounded(p.scaled_radius(rems(0.5)))
                            .bg(if ix == selected_idx { p.active } else { p.sunken })
                            .border_1()
                            .border_color(if ix == selected_idx { p.accent } else { p.line })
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
                                    .child(unread_pill(r.mentions, true, &p))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .truncate()
                                            .child(r.name.clone()),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("inb-mnt-{ix}")), "Jump")
                                    .size(ButtonSize::Xs)
                                    .on_click(move |_, _, cx| {
                                        st_o.update(cx, |s, cx| {
                                            s.inbox_open = false;
                                            s.dispatch(Action::Open(id_o.clone()), cx);
                                        });
                                    }),
                            )
                    }))
                    .into_any_element()
            }
        }

        InboxTab::Invites => {
            if welcomes.is_empty()
                && join_requests.is_empty()
                && sent_join_requests.is_empty()
                && answered_join_requests < 2
            {
                empty_note(
                    "No pending group welcomes, join approvals or rooms waiting to join.",
                    &p,
                )
            } else {
                let st_dismiss = store.clone();
                let welcome_base = usize::from(answered_join_requests >= 2);
                let jr_base = welcome_base + welcomes.len();
                let waiting_base = jr_base + join_requests.len();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .when(answered_join_requests >= 2, |d| {
                        d.child(
                            div()
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .rounded(p.scaled_radius(rems(0.5)))
                                .bg(if selected_idx == 0 { p.active } else { p.sunken })
                                .border_1()
                                .border_color(if selected_idx == 0 { p.accent } else { p.line })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Text::metric(answered_join_requests.to_string())
                                                .text_size(px(12.0))
                                                .color(p.muted),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.muted)
                                                .child("answered join requests stored"),
                                        ),
                                )
                                .child(
                                    Button::new("inb-dismiss-answered", "Dismiss Answered")
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(move |_, _, cx| {
                                            st_dismiss.update(cx, |s, cx| {
                                                s.cordn_cmd(
                                                    CordnCommand::DismissAnsweredJoinRequests,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        )
                    })
                    .when(!welcomes.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.muted)
                                .child("GROUP INVITES"),
                        )
                        .children(welcomes.into_iter().enumerate().map(|(ix, w)| {
                            let st_acc = store.clone();
                            let st_dec = store.clone();
                            let kp_acc = w.kp_ref.clone();
                            let kp_dec = w.kp_ref.clone();
                            let row_sel = welcome_base + ix == selected_idx;
                            // A colliding invite warns, and the choice —
                            // both rooms, or neither — stays theirs.
                            let collision = match crate::ui::store::welcome_collision(
                                w.group_id.as_deref(),
                                &w.group_name,
                                &rooms,
                            ) {
                                Some(crate::ui::store::WelcomeCollision::SameGroup) => {
                                    Some("You're already in this group. Accepting adds it again — Hushroom doesn't support the same group on more than one coordinator. You can decide later which one to delete.")
                                }
                                Some(crate::ui::store::WelcomeCollision::SameName) => {
                                    Some("You already have a room with this name. Accepting keeps both — Hushroom doesn't support the same group on more than one coordinator. You can decide later which one to delete.")
                                }
                                None => None,
                            };
                            div()
                                .w_full()
                                .p_2p5()
                                .rounded(p.scaled_radius(rems(0.5)))
                                .bg(if row_sel { p.active } else { p.sunken })
                                .border_1()
                                .border_color(if row_sel { p.accent } else { p.line })
                                .flex()
                                .flex_col()
                                .gap_2()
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
                                                .child(if w.group_name.is_empty() {
                                                    "Encrypted Group".to_owned()
                                                } else {
                                                    w.group_name
                                                }),
                                        )
                                        .child(Badge::new("Welcome").variant(BadgeVariant::Active)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.muted)
                                        .child(format!(
                                            "Invited by {}{} · Coord {}",
                                            if w.inviter_name.is_empty() {
                                                short_id(&w.inviter_pubkey)
                                            } else {
                                                w.inviter_name
                                            },
                                            match w.member_count {
                                                Some(n) if n > 2 => format!(" · {n} members"),
                                                _ => String::new(),
                                            },
                                            short_id(&w.coordinator)
                                        )),
                                )
                                .when_some(collision, |d, note| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .gap_1p5()
                                            .child(
                                                Icon::new(Lucide::TriangleAlert)
                                                    .size(px(13.0))
                                                    .color(p.loud),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(11.0))
                                                    .text_color(p.loud)
                                                    .child(note),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Button::new(
                                                SharedString::from(format!("w-acc-{ix}")),
                                                "Accept",
                                            )
                                            .size(ButtonSize::Xs)
                                            .on_click(move |_, _, cx| {
                                                st_acc.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::AcceptWelcome {
                                                            kp_ref: kp_acc.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .child(
                                            Button::new(
                                                SharedString::from(format!("w-dec-{ix}")),
                                                "Decline",
                                            )
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, _, cx| {
                                                st_dec.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::DeclineWelcome {
                                                            kp_ref: kp_dec.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        ),
                                )
                        }))
                    })
                    .when(!join_requests.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.accent)
                                .child("ADMIN JOIN APPROVALS"),
                        )
                        .children(join_requests.into_iter().enumerate().map(|(ix, jr)| {
                            let row_sel = jr_base + ix == selected_idx;
                            let st_app = store.clone();
                            let st_dec = store.clone();
                            let g_app = jr.gid.clone();
                            let r_app = jr.requester_pk.clone();
                            let g_dec = jr.gid.clone();
                            let r_dec = jr.requester_pk.clone();
                            div()
                                .w_full()
                                .p_2p5()
                                .rounded(p.scaled_radius(rems(0.5)))
                                .bg(if row_sel { p.active } else { p.sunken })
                                .border_1()
                                .border_color(if row_sel { p.accent } else { p.accent.opacity(0.4) })
                                .flex()
                                .flex_col()
                                .gap_2()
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
                                                .child(if jr.requester_name.is_empty() {
                                                    short_id(&jr.requester_pk)
                                                } else {
                                                    jr.requester_name
                                                }),
                                        )
                                        .child(Badge::new("Admin Review").variant(BadgeVariant::Warning)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.muted)
                                        .child(format!(
                                            "Requests to join #{group}",
                                            group = if jr.group_name.is_empty() {
                                                short_id(&jr.gid)
                                            } else {
                                                jr.group_name
                                            }
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Button::new(
                                                SharedString::from(format!("jr-app-{ix}")),
                                                "Approve",
                                            )
                                            .size(ButtonSize::Xs)
                                            .icon(Lucide::Check)
                                            .on_click(move |_, _, cx| {
                                                st_app.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::ApproveJoinRequest {
                                                            gid: g_app.clone(),
                                                            requester_pk: r_app.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .child(
                                            Button::new(
                                                SharedString::from(format!("jr-dec-{ix}")),
                                                "Decline",
                                            )
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Destructive)
                                            .on_click(move |_, _, cx| {
                                                st_dec.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::DeclineJoinRequest {
                                                            gid: g_dec.clone(),
                                                            requester_pk: r_dec.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        ),
                                )
                        }))
                    })
                    .when(!sent_join_requests.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.muted)
                                .child("WAITING TO JOIN"),
                        )
                        .children(sent_join_requests.into_iter().enumerate().map(
                            |(ix, req)| {
                                let row_sel = waiting_base + ix == selected_idx;
                                let st_stop = store.clone();
                                let coordinator = req.coordinator.clone();
                                let gid = req.gid.clone();
                                let room_name = req
                                    .name
                                    .filter(|name| !name.trim().is_empty())
                                    .unwrap_or_else(|| format!("Room {}", short_id(&req.gid)));
                                div()
                                    .w_full()
                                    .p_2p5()
                                    .rounded(p.scaled_radius(rems(0.5)))
                                    .bg(if row_sel { p.active } else { p.sunken })
                                    .border_1()
                                    .border_color(if row_sel { p.accent } else { p.line })
                                    .flex()
                                    .flex_col()
                                    .gap_2()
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
                                                    .child(room_name),
                                            )
                                            .child(
                                                Badge::new("Waiting")
                                                    .variant(BadgeVariant::Secondary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(p.muted)
                                            .child(format!(
                                                "Asked to join · approval pending · Coord {}",
                                                short_id(&req.coordinator)
                                            )),
                                    )
                                    .child(
                                        div().flex().items_center().gap_2().child(
                                            Button::new(
                                                SharedString::from(format!("wj-stop-{ix}")),
                                                "Stop waiting",
                                            )
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .on_click(move |_, _, cx| {
                                                st_stop.update(cx, |s, cx| {
                                                    s.cordn_cmd(
                                                        CordnCommand::StopWaitingForJoin {
                                                            coordinator: coordinator.clone(),
                                                            gid: gid.clone(),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                        ),
                                    )
                            },
                        ))
                    })
                    .into_any_element()
            }
        }
    };

    let viewport = window.viewport_size();
    let vp = kit::base::resolve_viewport(window, cx);
    // A 420px corner popout cannot fit a phone window, so below this width
    // the Inbox becomes a full sheet under the top bar instead.
    let sheet = vp.width_px < 480.0;
    let (layer_top, safe_bottom) = if sheet {
        let top = if cfg!(any(target_os = "android", target_os = "ios")) {
            vp.safe_area.top + 48.0
        } else {
            36.0
        };
        (px(top), if cfg!(any(target_os = "android", target_os = "ios")) { vp.safe_area.bottom } else { 0.0 })
    } else {
        (px(34.0), 0.0)
    };
    let layer_h = (viewport.height - layer_top).max(px(0.0));

    let keys = window.use_keyed_state("inbox-keys", cx, |_, cx| InboxKeys {
        focus: cx.focus_handle(),
        claimed: std::cell::Cell::new(false),
    });
    let inbox_focus = {
        let k = keys.read(cx);
        let fh = k.focus.clone();
        if !cfg!(any(target_os = "android", target_os = "ios"))
            && !fh.contains_focused(window, cx)
            && (!k.claimed.get() || window.focused(cx).is_none())
        {
            k.claimed.set(true);
            window.focus(&fh, cx);
        }
        fh
    };

    let popout = div()
        .id("inbox-popout")
        .occlude()
        .track_focus(&inbox_focus)
        .key_context("HushroomInbox")
        .on_action(move |_: &InboxUp, _, cx| {
            st_up.update(cx, |s, cx| s.inbox_move(-1, cx));
        })
        .on_action(move |_: &InboxDown, _, cx| {
            st_down.update(cx, |s, cx| s.inbox_move(1, cx));
        })
        .on_action(move |_: &InboxLeft, _, cx| {
            st_left.update(cx, |s, cx| s.inbox_step_tab(false, cx));
        })
        .on_action(move |_: &InboxRight, _, cx| {
            st_right.update(cx, |s, cx| s.inbox_step_tab(true, cx));
        })
        .on_action(move |_: &InboxSubmit, _, cx| {
            st_submit.update(cx, |s, cx| s.inbox_activate(cx));
        })
        .overflow_hidden()
        .absolute()
        .when(sheet, |d| d.top_0().left_0().right_0().bottom_0())
        .when(!sheet, |d| {
            d.top(px(6.0)).right_4().w(px(420.0)).h(px(470.0))
        })
        .rounded(p.scaled_radius(rems(0.75)))
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .shadow_xl()
        .flex()
        .flex_col()
        .when(sheet && safe_bottom > 0.0, |d| d.pb(px(safe_bottom)))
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
                        .child(Icon::new(Lucide::Inbox).size(px(15.0)).color(p.accent))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .child("Inbox"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(icon_btn(
                            "inbox-poll-btn",
                            Lucide::RefreshCw,
                            "Poll Relays for Invites & Join Requests",
                            false,
                            Side::Bottom,
                            &p,
                            move |_, cx| {
                                st_poll.update(cx, |s, cx| {
                                    s.cordn_cmd(CordnCommand::PollInbox, cx);
                                });
                            },
                        ))
                        .child(icon_btn(
                            "inbox-close-btn",
                            Lucide::X,
                            "Close Inbox",
                            false,
                            Side::Bottom,
                            &p,
                            move |_, cx| {
                                st_close.update(cx, |s, cx| {
                                    s.inbox_open = false;
                                    cx.notify();
                                });
                            },
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_center()
                .child(segmented_tabs(
                    "inbox-tabs",
                    vec![
                        SegmentedTab::new("inb-unreads", "Unreads", tab_idx == 0)
                            .icon(Lucide::MessageSquare)
                            .count(unread_count),
                        SegmentedTab::new("inb-mentions", "Mentions", tab_idx == 1)
                            .icon(Lucide::AtSign)
                            .count(mention_count),
                        SegmentedTab::new("inb-invites", "Invites", tab_idx == 2)
                            .icon(Lucide::UserPlus)
                            .count(invite_count),
                    ],
                    &p,
                    move |idx, _, cx| {
                        st_tab.update(cx, |s, cx| {
                            s.inbox_tab = match idx {
                                0 => InboxTab::Unreads,
                                1 => InboxTab::Mentions,
                                _ => InboxTab::Invites,
                            };
                            s.inbox_selected_idx = 0;
                            s.inbox_scroll
                                .update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                            cx.notify();
                        });
                    },
                )),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("inbox-scroll-vp", &scroll_state).child(
                        div().w_full().p_3().flex().flex_col().child(body),
                    ),
                ),
        );

    div()
        .absolute()
        .size_0()
        .child(
            deferred(
                anchored()
                    .position(point(px(0.0), layer_top))
                    .child(
                        div()
                            .id("inbox-layer")
                            .relative()
                            .w(viewport.width)
                            .h(layer_h)
                            .child(
                                div()
                                    .id("inbox-backdrop")
                                    .occlude()
                                    .absolute()
                                    .inset_0()
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        st_backdrop.update(cx, |s, cx| {
                                            s.inbox_open = false;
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

fn empty_note(text: &str, p: &HushroomPalette) -> gpui::AnyElement {
    div()
        .w_full()
        .py_6()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .text_color(p.muted)
        .child(text.to_owned())
        .into_any_element()
}
