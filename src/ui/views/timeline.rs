//! Smooth, sticky bottom-anchored chat timeline (`SmoothScrollViewport` + `SmoothScrollState::new_sticky()`)
//! with 120–240Hz cubic ease-out impulse wheel scrolling, 1:1 touchpad tracking,
//! window-culled message rendering (eliminating resize/sidebar re-expansion text redraw spikes),
//! LiveKit E2EE Voice & Video Call stage (supporting VOIP + camera video in the same call),
//! history pagination, unread banner, exact row-measured Jump-to-Message gliding, and Jump-to-Present pill.

use anthos_icons::{Icon, Lucide};
use anthos_scroll::SmoothScrollViewport;
use anthos_ui::{Button, ButtonSize, ButtonVariant};
use gpui::{
    App, Bounds, Entity, FontWeight, MouseButton, Pixels, Window, div, prelude::*, px, svg,
};
use umbra_core::application::Action;

use crate::ui::{
    store::UmbraStore,
    theme::UmbraPalette,
    views::{call_stage::render_in_room_call_stage, message_row::render_message_row},
};

/// Maximum message rows mounted simultaneously in the timeline viewport to prevent
/// text re-shaping spikes when sidebars collapse or re-expand.
const MAX_MOUNTED_MESSAGES: usize = 36;
const ESTIMATED_ROW_HEIGHT: f32 = 54.0;

pub fn render_timeline(
    store: &Entity<UmbraStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    render_timeline_with_options(store, true, window, cx)
}

pub fn render_timeline_with_options(
    store: &Entity<UmbraStore>,
    show_in_room_call_stage: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<UmbraPalette>().clone();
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
        timeline_scroll,
        timeline_item_tops,
        synced_jump_seq,
        synced_unread_seq,
        voice_state,
        has_active_call_ann,
    ) = {
        let s = store.read(cx);
        let sel_room = s.app.state.selected_room().cloned();
        let active_ann = sel_room.as_ref().is_some_and(|r| {
            s.app
                .state
                .staircase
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
            s.timeline_scroll.clone(),
            s.timeline_item_tops.clone(),
            s.synced_jump_seq,
            s.synced_unread_seq,
            s.app.state.voice.clone(),
            active_ann,
        )
    };

    let Some(room) = selected_room else {
        return render_no_room_selected(&p);
    };

    let count = messages.len();

    // Handle programmatic Jump-to-Message or Jump-to-Unread requests with smooth scroll glide
    let mut jump_target_idx: Option<usize> = None;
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
        }
    }

    if next_jump_seq != synced_jump_seq || next_unread_seq != synced_unread_seq {
        store.update(cx, |s, _| {
            s.synced_jump_seq = next_jump_seq;
            s.synced_unread_seq = next_unread_seq;
        });
        if let Some(pos) = jump_target_idx {
            let measured_top = timeline_item_tops.borrow().get(pos).copied();
            timeline_scroll.update(cx, |sc, cx| {
                let target_y = measured_top.unwrap_or_else(|| {
                    let frac = pos as f32 / count.max(1) as f32;
                    frac * sc.max_offset_y()
                });
                sc.scroll_to_offset((target_y - 24.0).max(0.0), window, cx);
            });
        }
    }

    let (scrolled_up, scroll_y, max_scroll_y) = {
        let sc = timeline_scroll.read(cx);
        (
            !sc.is_near_bottom(32.0),
            sc.scroll_y(),
            sc.max_offset_y().max(1.0),
        )
    };
    let highlighted_item = jump.as_ref().map(|(id, _)| id.clone());

    let store_earlier = store.clone();
    let store_unread_bar = store.clone();
    let store_present = store.clone();
    let scroll_for_present = timeline_scroll.clone();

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
        // Window-cull mounted message rows so sidebar collapse/re-expansion never has to
        // re-shape hundreds of offscreen message paragraphs at once.
        let (start_ix, end_ix, top_spacer_h, bottom_spacer_h) = if count <= MAX_MOUNTED_MESSAGES {
            (0, count, 0.0, 0.0)
        } else if !scrolled_up {
            let start = count.saturating_sub(MAX_MOUNTED_MESSAGES);
            (start, count, start as f32 * ESTIMATED_ROW_HEIGHT, 0.0)
        } else {
            let frac = (scroll_y / max_scroll_y).clamp(0.0, 1.0);
            let approx_center = ((frac * count as f32) as usize).min(count.saturating_sub(1));
            let half = MAX_MOUNTED_MESSAGES / 2;
            let start = approx_center
                .saturating_sub(half)
                .min(count.saturating_sub(MAX_MOUNTED_MESSAGES));
            let end = (start + MAX_MOUNTED_MESSAGES).min(count);
            (
                start,
                end,
                start as f32 * ESTIMATED_ROW_HEIGHT,
                count.saturating_sub(end) as f32 * ESTIMATED_ROW_HEIGHT,
            )
        };

        let mut rows: Vec<gpui::AnyElement> =
            Vec::with_capacity((end_ix - start_ix) + 2);
        if top_spacer_h > 0.0 {
            rows.push(
                div()
                    .w_full()
                    .h(px(top_spacer_h))
                    .flex_shrink_0()
                    .into_any_element(),
            );
        }
        for ix in start_ix..end_ix {
            let msg = &messages[ix];
            let prev = ix
                .checked_sub(1)
                .and_then(|p_ix| messages.get(p_ix))
                .map(|m| m.as_ref());
            rows.push(render_message_row(
                store,
                ix,
                msg.as_ref(),
                prev,
                first_unread.as_deref(),
                highlighted_item.as_deref(),
                window,
                cx,
            ));
        }
        if bottom_spacer_h > 0.0 {
            rows.push(
                div()
                    .w_full()
                    .h(px(bottom_spacer_h))
                    .flex_shrink_0()
                    .into_any_element(),
            );
        }

        let tops_writer = timeline_item_tops;
        div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                SmoothScrollViewport::new("chat-timeline-scroll-vp", &timeline_scroll).child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .pt_2()
                        .pb(px(18.0))
                        .children(rows)
                        .on_children_prepainted(move |bounds: Vec<Bounds<Pixels>>, _, _| {
                            if start_ix == 0 {
                                let mut tops = tops_writer.borrow_mut();
                                tops.clear();
                                if let Some(first) = bounds.first() {
                                    let base_y = f32::from(first.origin.y);
                                    tops.extend(
                                        bounds
                                            .iter()
                                            .map(|b| (f32::from(b.origin.y) - base_y).max(0.0)),
                                    );
                                }
                            }
                        }),
                ),
            )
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
                    .child("You have unread messages above")
                    .child(
                        div()
                            .id("jump-unread-btn")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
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
                        scroll_for_present.update(cx, |sc, cx| {
                            sc.scroll_to_bottom(window, cx);
                        });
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
        .into_any_element()
}

fn render_room_welcome(
    name: &str,
    direct: bool,
    encrypted: bool,
    p: &UmbraPalette,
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
        .child(
            div()
                .text_xs()
                .text_color(p.muted)
                .child(if direct {
                    format!("This is the start of your direct message history with {name}.")
                } else {
                    format!("This is the start of the #{name} group channel.")
                }),
        )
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
                    .child("End-to-end encrypted with OpenMLS (RFC 9420) & NIP-59 gift-wrap"),
            )
        })
        .into_any_element()
}

fn render_no_room_selected(p: &UmbraPalette) -> gpui::AnyElement {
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
                .path("brand/umbra-symbolic.svg")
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
                .child("Choose a DM or group channel from the sidebar, or press Ctrl+K to jump anywhere."),
        )
        .into_any_element()
}
