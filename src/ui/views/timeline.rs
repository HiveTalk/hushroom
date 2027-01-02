//! Smooth, sticky bottom-anchored chat timeline (`SmoothScrollViewport` + `SmoothScrollState::new_sticky()`)
//! with 120–240Hz cubic ease-out impulse wheel scrolling, 1:1 touchpad tracking,
//! window-culled message rendering (eliminating resize/sidebar re-expansion text redraw spikes),
//! LiveKit E2EE Voice & Video Call stage (supporting VOIP + camera video in the same call),
//! history pagination, unread banner, exact row-measured Jump-to-Message gliding, and Jump-to-Present pill.

use gpui::{
    App, Entity, FontWeight, ListOffset, MouseButton, SharedString, Window, div, list, prelude::*,
    px, rems, svg,
};
use hushroom_core::application::Action;
use kit::icons::{Icon, Lucide};
use kit::ui::{Button, ButtonSize, ButtonVariant, Pressable};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::{call_stage::render_in_room_call_stage, message_row::render_message_row},
};

fn row_layout_stamp(msg: &hushroom_core::chat::ChatMessage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    msg.item.hash(&mut hasher);
    msg.edited.hash(&mut hasher);
    msg.deleted.hash(&mut hasher);
    msg.embeds.len().hash(&mut hasher);
    msg.reactions.is_empty().hash(&mut hasher);
    for att in &msg.attachments {
        att.dimensions.hash(&mut hasher);
        att.image.hash(&mut hasher);
        att.video.hash(&mut hasher);
    }
    hasher.finish()
}

pub fn render_timeline(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    render_timeline_with_options(store, true, window, cx)
}

pub fn render_timeline_with_options(
    store: &Entity<HushroomStore>,
    show_in_room_call_stage: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let (
        selected_room,
        messages,
        history_start,
        loading_history,
        history_failed,
        detached,
        first_unread,
        unread_jump,
        jump,
        caught_up,
        timeline_list,
        list_sync,
        prev_stamps,
        synced_jump_seq,
        synced_unread_seq,
        voice_state,
        has_active_call_ann,
        starter_card,
        invite_count,
        selected_count,
    ) = {
        let s = store.read(cx);
        let sel_room = s.app.state.selected_room().cloned();
        let active_ann = sel_room.as_ref().is_some_and(|r| {
            s.app
                .state
                .cordn
                .as_ref()
                .is_some_and(|snap| snap.active_calls.contains_key(&r.id))
        });
        (
            sel_room,
            s.app.state.messages.clone(),
            s.app.state.history_start,
            s.app.state.loading_history,
            s.app.state.history_failed,
            s.app.state.detached,
            s.app.state.first_unread.clone(),
            s.app.state.unread_jump,
            s.app.state.jump.clone(),
            s.app.state.caught_up,
            s.timeline_list.clone(),
            s.timeline_list_sync.clone(),
            s.timeline_row_stamps.clone(),
            s.synced_jump_seq,
            s.synced_unread_seq,
            s.app.state.voice.clone(),
            active_ann,
            starter_card_eligible(&s),
            s.pending_welcome_count(),
            s.selected_message_ids.len(),
        )
    };

    let Some(room) = selected_room else {
        #[cfg(feature = "cordn")]
        {
            if starter_card {
                return render_starter_card(store, invite_count, &p, cx);
            }
        }
        #[cfg(not(feature = "cordn"))]
        let _ = (starter_card, invite_count);
        return render_no_room_selected(&p);
    };

    let count = messages.len();

    // Synchronize the virtualized list's item count with the message stream.
    // Appends extend the tail; history prepends splice at the front — the list
    // shifts its item-anchored scroll position forward automatically, so the
    // viewport never moves when earlier history arrives. Anything else (gaps
    // backfilled, redactions, reordering) falls back to a full reset.
    {
        let first_id = messages.first().map(|m| m.item.clone());
        let last_id = messages.last().map(|m| m.item.clone());
        let stamps: Vec<u64> = messages.iter().map(|m| row_layout_stamp(m)).collect();
        let (prev_count, prev_first, prev_last) = list_sync;
        let mut tracker = (count, first_id.clone(), last_id.clone());
        if prev_count != count || prev_first != first_id || prev_last != last_id {
            if count > prev_count && prev_first == first_id && prev_last != last_id {
                // Pure append at the tail.
                timeline_list.splice(prev_count..prev_count, count - prev_count);
                for ix in 0..prev_count {
                    if prev_stamps.get(ix) != Some(&stamps[ix]) {
                        timeline_list.remeasure_items(ix..ix + 1);
                    }
                }
            } else if count > prev_count && prev_last == last_id && prev_first != first_id {
                // Pure prepend of earlier history.
                let added = count - prev_count;
                timeline_list.splice(0..0, added);
                for ix in 0..prev_count {
                    if prev_stamps.get(ix) != Some(&stamps[added + ix]) {
                        timeline_list.remeasure_items((added + ix)..(added + ix + 1));
                    }
                }
            } else {
                // Full resync: uniform 54px hints pre-populate every row so the
                // whole history is scrollable from the first frame; real
                // measurements replace the hints as rows render.
                timeline_list.reset_with_uniform_height(count, px(54.0));
            }
        } else {
            tracker = (prev_count, prev_first, prev_last);
            for ix in 0..count {
                if prev_stamps.get(ix) != Some(&stamps[ix]) {
                    timeline_list.remeasure_items(ix..ix + 1);
                }
            }
        }
        store.update(cx, |s, _| {
            s.timeline_list_sync = tracker;
            s.timeline_row_stamps = stamps;
        });
    }

    // Handle programmatic Jump-to-Message or Jump-to-Unread requests
    let mut jump_target_idx: Option<usize> = None;
    let mut unread_target = false;
    let mut next_jump_seq = synced_jump_seq;
    let mut next_unread_seq = synced_unread_seq;

    if let Some((ref target_item, seq)) = jump
        && synced_jump_seq != seq
    {
        next_jump_seq = seq;
        jump_target_idx = messages.iter().position(|m| m.item == *target_item);
    }

    if synced_unread_seq != unread_jump {
        next_unread_seq = unread_jump;
        if let Some(ref u_item) = first_unread {
            jump_target_idx = messages.iter().position(|m| m.item == *u_item);
            unread_target = true;
        }
    }

    if next_jump_seq != synced_jump_seq || next_unread_seq != synced_unread_seq {
        store.update(cx, |s, _| {
            s.synced_jump_seq = next_jump_seq;
            s.synced_unread_seq = next_unread_seq;
        });
        if let Some(pos) = jump_target_idx {
            if unread_target {
                // Open where the reader left off: park the last-read message
                // at the top, with the "New" divider below it. `scroll_to`
                // also stops tail-following, which `scroll_to_reveal_item`
                // does not, so the list would otherwise snap to the newest.
                timeline_list.scroll_to(ListOffset {
                    item_ix: pos.saturating_sub(1),
                    offset_in_item: px(0.0),
                });
            } else {
                // A list following its newest message is put back at the end
                // by its next layout, whatever was revealed, so it stops
                // following first. It follows again once back at the end.
                timeline_list.pause_following_tail();
                timeline_list.scroll_to_reveal_item(pos);
            }
        }
    }

    // Tail-following disengages when the user scrolls up and re-engages at
    // the bottom — the inverse is exactly "scrolled up".
    let scrolled_up = !timeline_list.is_following_tail();
    let highlighted_item = jump.as_ref().map(|(id, _)| id.clone());

    let store_earlier = store.clone();
    let store_unread_bar = store.clone();
    let store_present = store.clone();
    let list_for_present = timeline_list.clone();

    let in_call_here =
        voice_state.active() && voice_state.room.as_deref() == Some(room.id.as_str());
    let show_call_stage = show_in_room_call_stage
        && (in_call_here || room.voice || has_active_call_ann || room.voice_started.is_some());

    let call_stage_el: Option<gpui::AnyElement> = show_call_stage.then(|| {
        render_in_room_call_stage(
            store,
            &room,
            &voice_state,
            in_call_here,
            has_active_call_ann,
            window,
            &p,
            cx,
        )
    });

    let timeline_body: gpui::AnyElement = if count == 0 {
        render_room_welcome(&room.name, room.direct, room.encrypted, &p)
    } else {
        // The list element virtualizes rows natively: it measures real row
        // heights as they render, anchors the scroll position to items rather
        // than pixels, and lays out only the visible range plus overdraw —
        // no spacers, no estimated heights, no positional drift.
        let rows_messages = messages.clone();
        let rows_store = store.clone();
        let rows_unread = first_unread.clone();
        let rows_highlight = highlighted_item.clone();
        // While the list scrolls, remember when so the date pill can show.
        let scroll_store = store.clone();
        timeline_list.set_scroll_handler(move |_, _, cx| {
            scroll_store.update(cx, |s, cx| s.note_timeline_scroll(cx));
        });
        let date_pill = {
            let scrolling = store
                .read(cx)
                .timeline_last_scroll
                .is_some_and(|t| t.elapsed() < crate::ui::store::HushroomStore::SCROLL_DATE_LINGER);
            let top_ix = timeline_list
                .logical_scroll_top()
                .item_ix
                .min(messages.len().saturating_sub(1));
            let label = messages
                .get(top_ix)
                .map(|m| hushroom_core::clock::day(m.timestamp))
                .filter(|d| !d.is_empty());
            (scrolling && !timeline_list.is_following_tail())
                .then_some(label)
                .flatten()
                .map(|label| {
                    div()
                        .absolute()
                        .top(px(10.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(p.panel.opacity(0.92))
                                .border_1()
                                .border_color(p.line)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.secondary)
                                .child(label),
                        )
                        .into_any_element()
                })
        };
        let list_for_vis = timeline_list.clone();
        let list_el = list(timeline_list.clone(), move |ix, window, cx| {
            if rows_store.read(cx).record_rendered_timeline_row(ix) {
                let st_vis = rows_store.clone();
                let list_vis = list_for_vis.clone();
                cx.defer(move |app| {
                    let _ = st_vis.update(app, |s, cx| {
                        s.flush_timeline_layout(&list_vis, cx);
                    });
                });
            }
            let msg = &rows_messages[ix];
            let prev = ix
                .checked_sub(1)
                .and_then(|p_ix| rows_messages.get(p_ix))
                .map(|m| m.as_ref());
            render_message_row(
                &rows_store,
                ix,
                msg.as_ref(),
                prev,
                rows_unread.as_deref(),
                rows_highlight.as_deref(),
                window,
                cx,
            )
        })
        .size_full()
        .pt_2()
        .pb(px(18.0));

        // Proportional scrollbar indicator — the list element draws no
        // scrollbar of its own. Thumb length and position derive from the
        // list's own measured-content scroll math.
        let scrollbar_el = {
            let viewport_h = f32::from(timeline_list.viewport_bounds().size.height);
            let max_scroll = f32::from(timeline_list.max_offset_for_scrollbar().y);
            let scrolled = -f32::from(timeline_list.scroll_px_offset_for_scrollbar().y);
            if viewport_h > 1.0 && max_scroll > 1.0 {
                let content_h = viewport_h + max_scroll;
                let thumb_len = (viewport_h * viewport_h / content_h).max(28.0);
                let travel = (viewport_h - thumb_len).max(0.0);
                let thumb_top = (scrolled / max_scroll).clamp(0.0, 1.0) * travel;
                Some(
                    div()
                        .absolute()
                        .top(px(thumb_top))
                        .right(px(2.0))
                        .w(px(5.0))
                        .h(px(thumb_len))
                        .rounded_full()
                        .bg(p.muted.opacity(0.55))
                        .into_any_element(),
                )
            } else {
                None
            }
        };

        div()
            .relative()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .child(list_el)
            .children(scrollbar_el)
            .children(date_pill)
            .into_any_element()
    };

    div()
        .id("chat-timeline-stage")
        .relative()
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(p.chat)
        .flex()
        .flex_col()
        .children(call_stage_el)
        // Optional top unread jump banner
        .when(!caught_up && first_unread.is_some(), |d| {
            d.child(
                div()
                    .w_full()
                    .px_3()
                    .py_1()
                    .bg(p.accent)
                    .text_color(p.on_accent)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child("You have unread messages")
                    .child(
                        div()
                            .id("jump-unread-btn")
                            .px_2()
                            .py_0p5()
                            .rounded(p.scaled_radius(rems(0.25)))
                            .bg(p.on_accent.opacity(0.15))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                store_unread_bar.update(cx, |s, cx| {
                                    s.dispatch(Action::JumpToUnread, cx);
                                });
                            })
                            .child("Jump to Unread"),
                    ),
            )
        })
        // Optional "Load earlier history" header bar when history isn't at start
        .when(!history_start && count > 0, |d| {
            d.child(
                div()
                    .w_full()
                    .px_4()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Button::new(
                            "btn-load-earlier",
                            if loading_history {
                                "Loading earlier messages..."
                            } else if history_failed {
                                "Failed to load history · Retry"
                            } else {
                                "Load Earlier Messages"
                            },
                        )
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .disabled(loading_history)
                        .on_click(move |_, _, cx| {
                            store_earlier.update(cx, |s, cx| {
                                s.dispatch(Action::Earlier, cx);
                            });
                        }),
                    ),
            )
        })
        .child(timeline_body)
        .when(detached || scrolled_up, |d| {
            d.child(
                div()
                    .id("jump-to-present-pill")
                    .absolute()
                    .bottom_3()
                    .right_5()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.accent)
                    .shadow_md()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .hover(move |st| st.bg(p.hover))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        list_for_present.scroll_to_end();
                        store_present.update(cx, |s, cx| {
                            s.dispatch(Action::JumpToPresent, cx);
                        });
                    })
                    .child(Icon::new(Lucide::ArrowDown).size(px(13.0)).color(p.accent))
                    .child(if detached {
                        "Back to Present"
                    } else {
                        "Scroll to Bottom"
                    }),
            )
        })
        .when(selected_count > 0, |d| {
            let st_copy = store.clone();
            let st_clear = store.clone();
            d.child(
                div()
                    .id("multi-message-selection-bar")
                    .absolute()
                    .bottom_3()
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px_4()
                            .py_2()
                            .rounded_full()
                            .bg(p.panel.opacity(0.96))
                            .border_1()
                            .border_color(p.accent)
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Icon::new(Lucide::CheckSquare)
                                            .size(px(14.0))
                                            .color(p.accent),
                                    )
                                    .child(format!(
                                        "{selected_count} message{} selected",
                                        if selected_count == 1 { "" } else { "s" }
                                    )),
                            )
                            .child(
                                Button::new("btn-copy-selected", "Copy Selected")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Default)
                                    .icon(Lucide::Copy)
                                    .on_click(move |_, _, cx| {
                                        st_copy.update(cx, |s, cx| s.copy_selected_messages(cx));
                                    }),
                            )
                            .child(
                                Button::new("btn-clear-selection", "Clear")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::X)
                                    .on_click(move |_, _, cx| {
                                        st_clear.update(cx, |s, cx| s.clear_selected_messages(cx));
                                    }),
                            ),
                    ),
            )
        })
        .into_any_element()
}

fn render_room_welcome(
    name: &str,
    direct: bool,
    encrypted: bool,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    div()
        .flex_1()
        .w_full()
        .min_w_0()
        .p_6()
        .flex()
        .flex_col()
        .justify_end()
        .gap_2()
        .child(
            div()
                .w(px(56.0))
                .h(px(56.0))
                .rounded_full()
                .bg(p.raised)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(if direct { Lucide::AtSign } else { Lucide::Hash })
                        .size(px(28.0))
                        .color(p.accent),
                ),
        )
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::BOLD)
                .text_color(p.text)
                .child(if direct {
                    name.to_owned()
                } else {
                    format!("Welcome to #{name}")
                }),
        )
        .child(div().text_xs().text_color(p.muted).child(if direct {
            format!("This is the start of your direct message history with {name}.")
        } else {
            format!("This is the start of the #{name} group channel.")
        }))
        .when(encrypted, |d| {
            d.child(
                div()
                    .mt_1()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(p.live)
                    .child(Icon::new(Lucide::Shield).size(px(14.0)).color(p.live))
                    .child("End-to-end encrypted with MLS (RFC 9420) & NIP-59 gift-wrap"),
            )
        })
        .into_any_element()
}

/// The `"No chats yet."` onboarding card replaces the generic placeholder
/// only while a signed-in, non-preview account has literally no rooms — once
/// any room exists the normal no-selection view returns.
#[cfg(feature = "cordn")]
fn starter_card_eligible(s: &HushroomStore) -> bool {
    s.app.state.account.is_some()
        && !s.app.state.preview
        && !s.app.state.busy
        && s.app.state.rooms.is_empty()
        && s.app.state.cordn.is_some()
}

#[cfg(not(feature = "cordn"))]
fn starter_card_eligible(_s: &HushroomStore) -> bool {
    false
}

#[cfg(feature = "cordn")]
fn render_starter_card(
    store: &Entity<HushroomStore>,
    invite_count: usize,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    use crate::ui::store::JoinTab;

    let starters = hushroom_core::cordn::instance::active().starter_groups;
    let mut join_buttons = Vec::with_capacity(starters.len());
    {
        let s = store.read(cx);
        for group in starters {
            let pending = s.starter_link_pending(group.link);
            let requested = s.starter_link_requested(group.link);
            let label: SharedString = if pending {
                "Sending request…".into()
            } else if requested {
                format!("Waiting to join {}", group.name).into()
            } else {
                format!("Join {}", group.name).into()
            };
            let st = store.clone();
            let link = group.link.to_owned();
            join_buttons.push(
                Button::new(format!("starter-join-{}", group.name), label)
                    .variant(ButtonVariant::Default)
                    .size(ButtonSize::Lg)
                    .full_width(true)
                    .disabled(pending || requested)
                    .on_click(move |_, _, cx| {
                        st.update(cx, |st, cx| st.request_starter_room(&link, cx));
                    }),
            );
        }
    }

    let tile = |id: &'static str,
                icon: Lucide,
                title: &'static str,
                caption: &'static str,
                tab: JoinTab| {
        let st = store.clone();
        let hover_bg = p.row_hover;
        Pressable::new(id)
            .on_click(move |_, _, cx| {
                st.update(cx, |st, cx| {
                    st.join_tab = tab;
                    st.dispatch(Action::OpenJoinServer, cx);
                });
            })
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap_1p5()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(p.line)
            .bg(p.raised)
            .state_style(kit::base::StateStyle::new().hover(move |st| st.bg(hover_bg)))
            .child(Icon::new(icon).size(px(16.0)).color(p.accent))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(title),
            )
            .child(div().text_xs().text_color(p.muted).child(caption))
            .into_any_element()
    };

    div()
        .flex_1()
        .w_full()
        .h_full()
        .bg(p.chat)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_4()
        .p_6()
        .child(
            div()
                .w_full()
                .max_w(px(440.0))
                .flex()
                .flex_col()
                .items_center()
                .gap_4()
                .p_6()
                .rounded_lg()
                .border_1()
                .border_color(p.line)
                .bg(p.raised)
                .child(
                    svg()
                        .path("hushroom/logo.svg")
                        .size(px(36.0))
                        .text_color(p.faint),
                )
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .child("No chats yet."),
                )
                .child(
                    div().text_xs().text_color(p.muted).text_center().child(
                        "Start a conversation, or join a community room to see how it feels.",
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(join_buttons),
                )
                .when(invite_count > 0, |d| {
                    let st = store.clone();
                    d.child(
                        Button::new(
                            "starter-open-invites",
                            format!("Open Inbox ({invite_count} invitations ready)"),
                        )
                        .variant(ButtonVariant::Outline)
                        .size(ButtonSize::Sm)
                        .full_width(true)
                        .icon(Lucide::Inbox)
                        .on_click(move |_, _, cx| {
                            st.update(cx, |st, cx| st.open_invites_inbox(cx));
                        }),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("The room opens automatically when you're let in."),
                )
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(3)
                        .gap_2()
                        .child(tile(
                            "starter-find-people",
                            Lucide::Users,
                            "Find people",
                            "Anyone you can reach",
                            JoinTab::NewDm,
                        ))
                        .child(tile(
                            "starter-create-group",
                            Lucide::FolderPlus,
                            "Create group",
                            "Invite people you know",
                            JoinTab::CreateGroup,
                        ))
                        .child(tile(
                            "starter-open-link",
                            Lucide::Link,
                            "Open a link",
                            "Paste a cordn1 link",
                            JoinTab::JoinLink,
                        )),
                ),
        )
        .into_any_element()
}

fn render_no_room_selected(p: &HushroomPalette) -> gpui::AnyElement {
    div()
        .flex_1()
        .w_full()
        .h_full()
        .bg(p.chat)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_6()
        .child(
            svg()
                .path("hushroom/logo.svg")
                .size(px(44.0))
                .text_color(p.faint),
        )
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.secondary)
                .child("No conversation selected"),
        )
        .child(
            div()
                .max_w(px(320.0))
                .text_xs()
                .text_color(p.muted)
                .child(if cfg!(target_os = "android") {
                    "Choose a DM or group channel from the sidebar, or tap Jump above to switch conversations."
                } else {
                    "Choose a DM or group channel from the sidebar, or press Ctrl+K to jump anywhere."
                }),
        )
        .into_any_element()
}
