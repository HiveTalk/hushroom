//! Single message row renderer for the virtualized timeline (`timeline.rs`):
//! - Cozy (avatar header vs grouped compact continuation) and Compact densities
//! - Day divider above the first message of each calendar day, and `"NEW"` divider above `first_unread`
//! - Reply spine (`Jump`), Edited indicator, Delivery state (`Sending`/`Waiting`/`Failed`)
//! - Rich Markdown + fenced code blocks, clickable `||spoiler||` spans, inline `cordn1...` invite cards
//! - Image previews (`ViewImage` -> `Lightbox`), spoiler blurred media, downloadable file `Attachment`s
//! - Voice message waveform playback (`ToggleVoiceMessage`), Interactive Polls (`Vote`, `AskEndPoll`)
//! - `BubbleReactions`, floating hover toolbar, and right-click `ContextMenu`.

use std::sync::Arc;

use super::voice_waveform::{VoiceState, VoiceWaveform};
use anthos_chess::{ChessPieceIcon, PieceStyle};
use gpui::{
    App, CursorStyle, Entity, EntityInputHandler, FontWeight, KeyDownEvent, MouseButton, Role,
    SharedString, Window, div, img, prelude::*, px, rems, rgb,
};
use hushroom_core::{
    application::Action,
    chat::{self, ChatMessage, Delivery},
};
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, Side};
use kit::ui::{
    Attachment, Badge, BadgeVariant, Bubble, BubbleVariant, Button, ButtonSize, ButtonVariant,
    Card, ContextMenu, DropdownMenu, DropdownMenuItem, Marker, MarkerVariant, Message,
    MessageAlign, Slider,
};

use crate::ui::{
    layout_prefs::MessageDensity,
    store::{EmojiTarget, HushroomStore},
    theme::{ClientStyle, HushroomPalette},
    views::{
        chat_markdown::{render_chat_message_content, render_embed_cards},
        common::{
            attach_tooltip, copy_with_toast, file_export_available, icon_btn, render_avatar,
            save_file_async,
        },
        composer::{
            ComposerEscape, ComposerNewline, ComposerSend, ComposerSubmit,
            ensure_composer_keybindings,
        },
    },
};

/// Determines whether `msg` starts a new Cozy header block or continues the previous sender's group.
/// A message longer than this many characters shows cut short while
/// "Collapse long messages" is on, as on cordn.net.
pub(crate) const COLLAPSE_CHARS: usize = 600;
/// How tall a long message shows cut short: twelve lines of body text.
const COLLAPSED_HEIGHT: f32 = 12.0 * 21.0;

/// Whether a message saying `body` shows cut short.
pub(crate) fn collapses(body: &str, enabled: bool) -> bool {
    // Its length in bytes is never less than in characters.
    enabled && body.len() > COLLAPSE_CHARS && body.chars().count() > COLLAPSE_CHARS
}

pub fn is_cozy_head(prev: Option<&ChatMessage>, cur: &ChatMessage, is_first_unread: bool) -> bool {
    if is_first_unread || cur.reply.is_some() || cur.notice.is_some() {
        return true;
    }
    let Some(p) = prev else {
        return true;
    };
    if starts_new_day(prev, cur) {
        return true;
    }
    if p.notice.is_some() || p.sender != cur.sender {
        return true;
    }
    cur.timestamp.saturating_sub(p.timestamp) > 420
}

/// Whether `cur` falls on a different local calendar day than `prev` (or is the first row),
/// so a day divider belongs above it. Rows with an unknown timestamp never start a day.
pub fn starts_new_day(prev: Option<&ChatMessage>, cur: &ChatMessage) -> bool {
    let Some(day) = hushroom_core::clock::date(cur.timestamp) else {
        return false;
    };
    prev.and_then(|p| hushroom_core::clock::date(p.timestamp)) != Some(day)
}

/// An attachment that plays in the viewer: a GIF, judged by its name, as
/// a chat shows only its first frame.
pub(crate) fn is_gif_attachment(att: &hushroom_core::chat::Attachment) -> bool {
    att.gif.is_some() || {
        let name = att.name.split(['?', '#']).next().unwrap_or("");
        name.to_ascii_lowercase().ends_with(".gif")
    }
}

#[allow(clippy::too_many_arguments)]
/// The look of a chat bubble. Your own messages sit on a light tint of the
/// accent rather than on the solid accent: the text in a bubble, its code
/// blocks and its cards keep the theme's own colors, and on a solid accent
/// that text could not be read in any theme.
pub(crate) fn bubble_variant(own: bool) -> BubbleVariant {
    if own {
        BubbleVariant::Tinted
    } else {
        BubbleVariant::Muted
    }
}

pub fn render_message_row(
    store: &Entity<HushroomStore>,
    ix: usize,
    msg: &ChatMessage,
    prev: Option<&ChatMessage>,
    first_unread_item: Option<&str>,
    highlighted_item: Option<&str>,
    _window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let item_id = msg.item.clone();
    let is_first_unread = first_unread_item == Some(item_id.as_str());
    let is_jumped = highlighted_item == Some(item_id.as_str());
    let day_label: Option<SharedString> = starts_new_day(prev, msg)
        .then(|| SharedString::from(hushroom_core::clock::day(msg.timestamp)));

    let (
        density,
        compact_flag,
        is_editing,
        edit_input,
        revealed_spoilers,
        pictures,
        author_avatar,
        voice_playback,
        video_state,
        video_popout_open,
        client_style,
        collapse_long,
        expanded,
        is_selected,
    ) = {
        let s = store.read(cx);
        let author_avatar = s
            .app
            .state
            .person(&msg.sender)
            .and_then(|m| m.avatar)
            .or_else(|| msg.avatar.clone());
        let is_editing = s.app.state.edit().is_some_and(|e| e.item == msg.item);
        let is_selected = !msg.id.is_empty() && s.selected_message_ids.contains(&msg.id);
        (
            s.layout.message_density,
            s.layout.message_density == MessageDensity::Compact,
            is_editing,
            s.edit_input.clone(),
            s.revealed_spoilers.clone(),
            s.app.state.pictures.clone(),
            author_avatar,
            s.app.state.voice_message.clone(),
            s.app.state.video.clone(),
            s.video_popout_open,
            s.layout.client_style,
            s.layout.collapse_long_messages.unwrap_or(true),
            s.expanded_messages.contains(&msg.item),
            is_selected,
        )
    };

    if let Some(ref notice) = msg.notice {
        let st_jmp = store.clone();
        let jump_target = match &notice.kind {
            chat::NoticeKind::Pinned(Some(target)) => Some(target.clone()),
            _ => None,
        };
        let sync_issue = matches!(notice.kind, chat::NoticeKind::SyncIssue);
        return div()
            .id(SharedString::from(format!("msg-notice-{ix}")))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when_some(day_label.clone(), |d, label| {
                d.child(Marker::new(label).variant(MarkerVariant::Separator))
            })
            .when(is_first_unread, |d| {
                d.child(Marker::new("NEW").variant(MarkerVariant::Separator))
            })
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if sync_issue {
                        Icon::new(Lucide::TriangleAlert)
                            .size(px(14.0))
                            .color(p.danger)
                    } else {
                        Icon::new(Lucide::Info).size(px(14.0)).color(p.accent)
                    })
                    .when(!sync_issue, |d| {
                        d.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(msg.author.clone()),
                        )
                    })
                    .child(if sync_issue {
                        // It has no author, and is long enough to wrap.
                        div().flex_1().min_w_0().child(notice.text.clone())
                    } else {
                        div().child(notice.text.clone())
                    })
                    .when_some(jump_target, |d, tid| {
                        d.child(
                            Button::new(SharedString::from(format!("ntc-jmp-{ix}")), "Jump")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    st_jmp.update(cx, |s, cx| {
                                        s.dispatch(Action::Jump(tid.clone()), cx);
                                    });
                                }),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.faint)
                            .child(msg.time.clone()),
                    ),
            )
            .into_any_element();
    }

    let show_header = !compact_flag && is_cozy_head(prev, msg, is_first_unread);
    let author_img = if show_header {
        let s = store.read(cx);
        author_avatar
            .as_deref()
            .and_then(|u| s.images.get_or_queue(u, &pictures))
    } else {
        None
    };

    let author_color = msg
        .color
        .map(rgb)
        .map(gpui::Hsla::from)
        .unwrap_or(if msg.own { p.accent } else { p.text });

    // Reply spine
    let reply_el: Option<gpui::AnyElement> = msg.reply.as_ref().map(|r| {
        let st_r = store.clone();
        let reply_item = r.item.clone();
        div()
            .id(SharedString::from(format!("msg-reply-spine-{ix}")))
            .w_full()
            .pl(px(18.0))
            .pb_0p5()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .text_color(p.muted)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(ref tid) = reply_item {
                    window.prevent_default();
                    cx.stop_propagation();
                    st_r.update(cx, |s, cx| s.dispatch(Action::Jump(tid.clone()), cx));
                }
            })
            .child(
                Icon::new(Lucide::CornerDownRight)
                    .size(px(12.0))
                    .color(p.reply_spine),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(
                        r.color
                            .map(rgb)
                            .map(gpui::Hsla::from)
                            .unwrap_or(p.secondary),
                    )
                    .child(format!("@{}", r.author)),
            )
            .child(div().flex_1().min_w_0().truncate().child(r.body.clone()))
            .into_any_element()
    });

    let chess_payload = msg.chess.clone().or_else(|| {
        chess_core::ChessWireMessage::decode_from_room(&msg.body).map(|wire| {
            let pgn = match &wire {
                chess_core::ChessWireMessage::SyncPgn { pgn, .. } => pgn.clone(),
                _ => String::new(),
            };
            chat::ChessNip64 {
                pgn,
                alt: Some("Hushroom Chess Session".to_owned()),
                game_id: Some(wire.game_id().to_owned()),
                wire_json: serde_json::to_string(&wire).ok(),
            }
        })
    });
    // An event is drawn as its card; its text is what a reply quotes.
    let hide_raw_wire_body =
        (msg.chess.is_none() && chess_payload.is_some()) || msg.event.is_some();

    // Body content OR inline editor
    let body_el: gpui::AnyElement = if is_editing {
        ensure_composer_keybindings(cx);
        let st_save = store.clone();
        let st_newline = store.clone();
        let st_save_btn = store.clone();
        let st_cancel_btn = store.clone();
        let st_esc = store.clone();
        let st_fallback = store.clone();
        let st_send = store.clone();
        let ei_enter = edit_input.clone();
        let ei = edit_input.clone();
        let ei_fallback = edit_input.clone();
        let ei_focus = edit_input.clone();

        div()
            .id(SharedString::from(format!("msg-edit-box-{ix}")))
            .key_context("HushroomEditInput")
            .role(Role::TextInput)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .p_2()
            .rounded(p.scaled_radius(rems(0.375)))
            .bg(p.field)
            .border_1()
            .border_color(p.accent)
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                let fh = ei_focus.read(cx).focus_handle.clone();
                if !fh.is_focused(window) {
                    window.focus(&fh, cx);
                }
            })
            // Enter saves or adds a line as settings say; Ctrl or ⌘ with it
            // always saves.
            .on_action(move |_: &ComposerSubmit, window, cx| {
                if st_save.read(cx).layout.enter_key.sends(false, false) {
                    st_save.update(cx, |s, cx| s.save_current_edit(cx));
                } else {
                    let next_text = ei_enter.update(cx, |inp, cx| {
                        inp.replace_text_in_range(None, "\n", window, cx);
                        inp.content.to_string()
                    });
                    st_save.update(cx, |s, cx| s.dispatch(Action::SetEditText(next_text), cx));
                }
            })
            .on_action(move |_: &ComposerSend, _, cx| {
                if st_send.read(cx).layout.enter_key.sends(false, true) {
                    st_send.update(cx, |s, cx| s.save_current_edit(cx));
                }
            })
            .on_action(move |_: &ComposerNewline, window, cx| {
                let next_text = ei.update(cx, |inp, cx| {
                    inp.replace_text_in_range(None, "\n", window, cx);
                    inp.content.to_string()
                });
                st_newline.update(cx, |s, cx| s.dispatch(Action::SetEditText(next_text), cx));
            })
            .on_action(move |_: &ComposerEscape, _, cx| {
                st_esc.update(cx, |s, cx| s.dispatch(Action::CancelEdit, cx));
            })
            .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.key == "enter" && k.modifiers.shift {
                    let next_text = ei_fallback.update(cx, |inp, cx| {
                        inp.replace_text_in_range(None, "\n", window, cx);
                        inp.content.to_string()
                    });
                    st_fallback.update(cx, |s, cx| s.dispatch(Action::SetEditText(next_text), cx));
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .w_full()
                    .min_h(px(22.0))
                    .text_sm()
                    .flex()
                    .flex_col()
                    .child(edit_input),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.0))
                    .text_color(p.muted)
                    .child("Enter to save · Shift+Enter newline · Esc to cancel")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(
                                    SharedString::from(format!("edit-cancel-{ix}")),
                                    "Cancel",
                                )
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    st_cancel_btn
                                        .update(cx, |s, cx| s.dispatch(Action::CancelEdit, cx));
                                }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("edit-save-{ix}")), "Save")
                                    .size(ButtonSize::Xs)
                                    .on_click(move |_, _, cx| {
                                        st_save_btn.update(cx, |s, cx| s.save_current_edit(cx));
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    } else if msg.deleted {
        div()
            .text_xs()
            .italic()
            .text_color(p.faint)
            .child("Message deleted")
            .into_any_element()
    } else if !hide_raw_wire_body && (!msg.body.is_empty() || !msg.embeds.is_empty()) {
        render_chat_message_content(
            store,
            ix,
            &msg.item,
            &msg.body,
            &msg.inline_emojis,
            &revealed_spoilers,
            msg.edited,
            &p,
            cx,
        )
    } else {
        div().into_any_element()
    };
    // A long message shows cut short, with a button to show it whole.
    let body_el = if !is_editing
        && !msg.deleted
        && !hide_raw_wire_body
        && collapses(&msg.body, collapse_long)
    {
        let st_more = store.clone();
        let item = msg.item.clone();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(if expanded {
                body_el
            } else {
                div()
                    .w_full()
                    .min_w_0()
                    .max_h(px(COLLAPSED_HEIGHT))
                    .overflow_hidden()
                    .child(body_el)
                    .into_any_element()
            })
            .child(
                div()
                    .id(SharedString::from(format!("msg-more-{ix}")))
                    .mt_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.muted)
                    .hover(|d| d.underline())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_more.update(cx, |s, cx| s.toggle_message_expanded(ix, &item, cx));
                    })
                    .child(if expanded { "Show less" } else { "Show more" }),
            )
            .into_any_element()
    } else {
        body_el
    };

    // Attachments (decoded images + downloadable file cards)
    let attachments_el: Vec<gpui::AnyElement> = msg
        .attachments
        .iter()
        .enumerate()
        .map(|(aix, att)| {
            let spoiler_key = (msg.item.clone(), aix + 10_000);
            let is_spoiler_revealed = !att.spoiler || revealed_spoilers.contains(&spoiler_key);
            if att.video {
                let (w, h) = att.dimensions.unwrap_or((480, 270));
                let scale = (420.0 / w.max(1) as f32)
                    .min(280.0 / h.max(1) as f32)
                    .min(1.0);
                let disp_w = (w as f32 * scale).clamp(160.0, 420.0);
                let disp_h = (h as f32 * scale).clamp(90.0, 280.0);
                let this_video = video_state
                    .as_ref()
                    .filter(|v| v.item == msg.item && v.index == aix)
                    .cloned();

                if let Some(vid) = this_video {
                    if video_popout_open {
                        let st_return = store.clone();
                        return div()
                            .id(SharedString::from(format!("att-vid-popped-{ix}-{aix}")))
                            .mt_1()
                            .w(px(disp_w))
                            .h(px(disp_h))
                            .rounded(p.scaled_radius(rems(0.5)))
                            .overflow_hidden()
                            .border_1()
                            .border_color(p.line)
                            .bg(gpui::black())
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                st_return.update(cx, |s, cx| s.set_video_popout(false, cx));
                            })
                            .child(
                                Icon::new(Lucide::Minimize2)
                                    .size(px(18.0))
                                    .color(gpui::white().opacity(0.85)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(gpui::white().opacity(0.8))
                                    .child("Playing in expanded viewer · Click to return"),
                            )
                            .into_any_element();
                    }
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
                    let st_toggle = store.clone();
                    let playing = vid.playing;
                    let has_controls = vid.frames.is_some() && vid.error.is_none();
                    let mut body = div()
                        .id(SharedString::from(format!("att-vid-play-{ix}-{aix}")))
                        .size_full()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_toggle.update(cx, |s, cx| {
                                s.dispatch(
                                    Action::Video(if playing {
                                        chat::VideoCommand::Pause
                                    } else {
                                        chat::VideoCommand::Play
                                    }),
                                    cx,
                                );
                            });
                        });
                    body = match (frame_img, vid.error.clone()) {
                        (Some(ri), _) => {
                            body.child(img(ri).size_full().object_fit(gpui::ObjectFit::Contain))
                        }
                        (None, Some(error)) => body
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_xs().text_color(p.muted).px_2().child(error)),
                        (None, None) => body.flex().items_center().justify_center().child(
                            div().text_xs().text_color(p.muted).child(if vid.loading {
                                "Loading video..."
                            } else {
                                "Opening..."
                            }),
                        ),
                    };
                    let st_stop = store.clone();
                    return div()
                        .relative()
                        .mt_1()
                        .w(px(disp_w))
                        .h(px(disp_h))
                        .rounded(p.scaled_radius(rems(0.5)))
                        .overflow_hidden()
                        .border_1()
                        .border_color(p.line)
                        .bg(gpui::black())
                        .child(body)
                        .when(!has_controls, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(6.0))
                                    .right(px(6.0))
                                    .id(SharedString::from(format!("att-vid-stop-{ix}-{aix}")))
                                    .w(px(if cfg!(target_os = "android") {
                                        crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                    } else {
                                        22.0
                                    }))
                                    .h(px(if cfg!(target_os = "android") {
                                        crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                    } else {
                                        22.0
                                    }))
                                    .rounded_full()
                                    .bg(gpui::black().opacity(0.6))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        st_stop.update(cx, |s, cx| {
                                            s.dispatch(Action::Video(chat::VideoCommand::Stop), cx);
                                        });
                                    })
                                    .child(
                                        Icon::new(Lucide::X).size(px(12.0)).color(gpui::white()),
                                    ),
                            )
                        })
                        .when(has_controls, |d| {
                            d.child(div().absolute().bottom_0().left_0().right_0().child(
                                render_video_controls_bar(
                                    store,
                                    &format!("vid-inline-{ix}-{aix}"),
                                    &vid,
                                    pos_ms,
                                    false,
                                    &p,
                                ),
                            ))
                        })
                        .into_any_element();
                }

                let st_play = store.clone();
                let play_item = msg.item.clone();
                let (pw, ph) = (disp_w as u32, disp_h as u32);
                return div()
                    .id(SharedString::from(format!("att-vid-{ix}-{aix}")))
                    .relative()
                    .mt_1()
                    .w(px(disp_w))
                    .h(px(disp_h))
                    .rounded(p.scaled_radius(rems(0.5)))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.line)
                    .bg(gpui::black())
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_play.update(cx, |s, cx| {
                            s.dispatch(
                                Action::PlayVideo {
                                    item: play_item.clone(),
                                    index: aix,
                                    width: pw * 2,
                                    height: ph * 2,
                                },
                                cx,
                            );
                        });
                    })
                    .child(
                        div()
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded_full()
                            .bg(gpui::white().opacity(0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(Lucide::Play).size(px(22.0)).color(gpui::white())),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .left(px(8.0))
                            .text_xs()
                            .text_color(gpui::white().opacity(0.8))
                            .child(att.name.clone()),
                    )
                    .into_any_element();
            }
            if att.image {
                let preview_img = if is_spoiler_revealed {
                    let s = store.read(cx);
                    att.preview
                        .as_ref()
                        .and_then(|pic| s.images.get_picture(pic))
                } else {
                    None
                };

                let (w, h) = att.dimensions.unwrap_or((360, 220));
                let scale = (380.0 / w.max(1) as f32)
                    .min(260.0 / h.max(1) as f32)
                    .min(1.0);
                let disp_w = (w as f32 * scale).clamp(120.0, 380.0);
                let disp_h = (h as f32 * scale).clamp(90.0, 260.0);

                if !is_spoiler_revealed {
                    let st_rev = store.clone();
                    let k = spoiler_key.clone();
                    return div()
                        .id(SharedString::from(format!("att-spoiler-{ix}-{aix}")))
                        .w(px(disp_w))
                        .h(px(disp_h))
                        .mt_1()
                        .rounded(p.scaled_radius(rems(0.5)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_rev.update(cx, |s, cx| {
                                s.revealed_spoilers.insert(k.clone());
                                cx.notify();
                            });
                        })
                        .child(Icon::new(Lucide::EyeOff).size(px(20.0)).color(p.muted))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .child("SPOILER — Click to reveal"),
                        )
                        .into_any_element();
                }

                let st_view = store.clone();
                let view_item = msg.item.clone();
                // Auto-load is off: its picture is fetched only when asked.
                let held = msg.held_media.contains(&aix);

                let box_el = div()
                    .id(SharedString::from(format!("att-img-{ix}-{aix}")))
                    .relative()
                    .mt_1()
                    .max_w(px(380.0))
                    .rounded(p.scaled_radius(rems(0.5)))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.line)
                    .bg(p.sunken)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_view.update(cx, |s, cx| {
                            let item = view_item.clone();
                            let action = if held {
                                Action::LoadMedia { item, index: aix }
                            } else {
                                Action::ViewImage { item, index: aix }
                            };
                            s.dispatch(action, cx);
                        });
                    });

                return match preview_img {
                    Some(render_img) => box_el
                        .w(px(disp_w))
                        .h(px(disp_h))
                        .child(crate::ui::image_view::contained(render_img))
                        // A chat shows a still; the viewer plays it.
                        .when(is_gif_attachment(att), |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .bottom(px(6.0))
                                    .left(px(6.0))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .bg(gpui::black().opacity(0.6))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        Icon::new(Lucide::Play).size(px(11.0)).color(gpui::white()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(gpui::white())
                                            .child("GIF"),
                                    ),
                            )
                        })
                        .into_any_element(),
                    // Waiting for its Load button, in a box of the size the
                    // picture will have, so the row doesn't move when it comes.
                    None if held => box_el
                        .w(px(disp_w))
                        .h(px(disp_h))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .child(Icon::new(Lucide::Image).size(px(20.0)).color(p.muted))
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(p.scaled_radius(rems(0.375)))
                                .border_1()
                                .border_color(p.line)
                                .bg(p.panel)
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(Icon::new(Lucide::Download).size(px(13.0)).color(p.text))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .child("Load media"),
                                ),
                        )
                        .into_any_element(),
                    // No preview yet: reserve the full dimensioned box so the
                    // row's height never changes when the preview decodes —
                    // unstable row heights defeat the list's scroll anchoring.
                    None => {
                        box_el
                            .w(px(disp_w))
                            .h(px(disp_h))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .child(Icon::new(Lucide::Image).size(px(20.0)).color(p.muted))
                            .child(div().text_xs().text_color(p.muted).child(
                                if att.preview_failed {
                                    "Preview unavailable"
                                } else {
                                    "Loading…"
                                },
                            ))
                            .into_any_element()
                    }
                };
            }

            let st_save = store.clone();
            let save_item = msg.item.clone();
            let save_name = att.name.clone();
            let file_att = Attachment::new(
                SharedString::from(format!("att-file-{ix}-{aix}")),
                att.name.clone(),
            )
            .icon(Lucide::File);
            let file_att = if file_export_available() {
                file_att
                    .meta(
                        att.size
                            .map(|sz| format!("{} · Click to save", chat::file_size(sz)))
                            .unwrap_or_else(|| "Click to save".to_owned()),
                    )
                    .on_click(move |_, _, cx| {
                        let item_cb = save_item.clone();
                        save_file_async(
                            "Save Attachment",
                            save_name.clone(),
                            &st_save,
                            cx,
                            move |path, s, cx| {
                                s.dispatch(
                                    Action::SaveAttachment {
                                        item: item_cb,
                                        index: aix,
                                        path,
                                    },
                                    cx,
                                );
                            },
                        );
                    })
            } else {
                match att.size {
                    Some(sz) => file_att.meta(chat::file_size(sz)),
                    None => file_att,
                }
            };
            div().mt_1().child(file_att).into_any_element()
        })
        .collect();
    // The pictures and videos of the events a message refers to go in those
    // events' cards; the rest are the message's own files.
    let mut embed_media: Vec<(usize, gpui::AnyElement)> = Vec::new();
    let attachments_el: Vec<gpui::AnyElement> = msg
        .attachments
        .iter()
        .zip(attachments_el)
        .filter_map(|(att, drawn)| match att.placement {
            chat::Placement::Embed(card) => {
                embed_media.push((card, drawn));
                None
            }
            // Drawn as the voice message below.
            chat::Placement::Voice if msg.voice.is_some() => None,
            _ => Some(drawn),
        })
        .collect();
    let embed_cards = if is_editing || msg.deleted || hide_raw_wire_body {
        Vec::new()
    } else {
        render_embed_cards(ix, &msg.embeds, embed_media, &p)
    };

    // Voice message waveform (Anthos VoiceWaveform)
    let voice_el: Option<gpui::AnyElement> = msg.voice.as_ref().map(|vm| {
        let playing = voice_playback
            .as_ref()
            .is_some_and(|vp| vp.item == msg.item && vp.playing);
        let st_play = store.clone();
        let st_wave = store.clone();
        let vm_item = msg.item.clone();
        let vm_item_wave = msg.item.clone();
        let secs = vm.duration_ms / 1000;
        let duration_label = format!("{}:{:02}", secs / 60, secs % 60);
        let samples: Vec<f32> = if vm.waveform.is_empty() {
            (0..24)
                .map(|bix| 0.22 + (((bix * 7) % 16) as f32 / 22.0))
                .collect()
        } else {
            vm.waveform
                .iter()
                .take(36)
                .map(|v| (*v as f32 / 255.0).clamp(0.12, 1.0))
                .collect()
        };

        div()
            .mt_1()
            .max_w(px(360.0))
            .p_2p5()
            .rounded(p.scaled_radius(rems(0.5)))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap_2p5()
            .child(icon_btn(
                SharedString::from(format!("vm-play-{ix}")),
                if playing { Lucide::Pause } else { Lucide::Play },
                if playing {
                    "Pause Voice Message"
                } else {
                    "Play Voice Message"
                },
                playing,
                Side::Top,
                &p,
                move |_, cx| {
                    st_play.update(cx, |s, cx| {
                        s.dispatch(Action::ToggleVoiceMessage(vm_item.clone()), cx);
                    });
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.0))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        st_wave.update(cx, |s, cx| {
                            s.dispatch(Action::ToggleVoiceMessage(vm_item_wave.clone()), cx);
                        });
                    })
                    .child(
                        VoiceWaveform::new(
                            SharedString::from(format!("vm-wave-{ix}")),
                            if playing {
                                VoiceState::Speaking
                            } else {
                                VoiceState::Idle
                            },
                        )
                        .bar_count(28)
                        .samples(samples)
                        .live_animate(playing)
                        .height(px(24.0)),
                    ),
            )
            // A recording whose sender didn't say how long it is shows no length.
            .when(vm.duration_ms > 0, |d| {
                d.child(div().text_xs().text_color(p.muted).child(duration_label))
            })
            .into_any_element()
    });

    // Poll card
    let poll_el: Option<gpui::AnyElement> = msg.poll.as_ref().map(|poll| {
        let total_votes: usize = poll.answers.iter().map(|a| a.votes).sum();
        let st_end = store.clone();
        let poll_item_end = msg.item.clone();
        div()
            .mt_1()
            .max_w(px(420.0))
            .child(
                Card::compact()
                    .title(poll.question.clone())
                    .description(if poll.finalized {
                        format!("Poll ended · {total_votes} votes")
                    } else if poll.multiselect {
                        format!("Select one or more · {total_votes} votes")
                    } else {
                        format!("Select one option · {total_votes} votes")
                    })
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .children(poll.answers.iter().enumerate().map(|(aix, ans)| {
                                let st_v = store.clone();
                                let v_item = msg.item.clone();
                                let ans_id = ans.id;
                                let current_mine: Vec<u64> = poll
                                    .answers
                                    .iter()
                                    .filter(|a| a.mine)
                                    .map(|a| a.id)
                                    .collect();
                                let multi = poll.multiselect;
                                let finalized = poll.finalized;
                                let pct = if total_votes > 0 {
                                    (ans.votes as f32 / total_votes as f32) * 100.0
                                } else {
                                    0.0
                                };

                                let is_mine = ans.mine;
                                div()
                                    .id(SharedString::from(format!("poll-opt-{ix}-{aix}")))
                                    .relative()
                                    .w_full()
                                    .p_2()
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .border_1()
                                    .border_color(if is_mine { p.accent } else { p.line })
                                    .bg(if is_mine { p.accent_soft } else { p.sunken })
                                    .when(!finalized, |d| {
                                        d.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            let next = if multi {
                                                let mut v = current_mine.clone();
                                                if let Some(pos) =
                                                    v.iter().position(|id| *id == ans_id)
                                                {
                                                    v.remove(pos);
                                                } else {
                                                    v.push(ans_id);
                                                }
                                                v
                                            } else if is_mine {
                                                vec![]
                                            } else {
                                                vec![ans_id]
                                            };
                                            st_v.update(cx, |s, cx| {
                                                s.dispatch(
                                                    Action::Vote {
                                                        item: v_item.clone(),
                                                        answers: next,
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(if ans.mine {
                                                Icon::new(Lucide::Check)
                                                    .size(px(13.0))
                                                    .color(p.accent)
                                            } else {
                                                Icon::new(Lucide::Square)
                                                    .size(px(13.0))
                                                    .color(p.muted)
                                            })
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text)
                                                    .child(ans.text.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.muted)
                                            .child(format!("{} ({:.0}%)", ans.votes, pct)),
                                    )
                            })),
                    )
                    .when(poll.can_end && !poll.finalized, |c| {
                        c.footer(
                            Button::new(SharedString::from(format!("poll-end-{ix}")), "End Poll")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Destructive)
                                .on_click(move |_, _, cx| {
                                    st_end.update(cx, |s, cx| {
                                        s.dispatch(Action::AskEndPoll(poll_item_end.clone()), cx);
                                    });
                                }),
                        )
                    }),
            )
            .into_any_element()
    });

    // Calendar event card
    let event_el: Option<gpui::AnyElement> = msg.event.as_ref().map(|event| {
        let sending = !matches!(msg.delivery, Delivery::Sent);
        crate::ui::views::calendar::card(store, ix, event, sending, &p, cx)
    });

    // NIP-64 (`kind: 64`) Chess interactive card
    let chess_el: Option<gpui::AnyElement> = chess_payload.map(|chess| {
        let parsed = if !chess.pgn.trim().is_empty() {
            chess_core::from_pgn(&chess.pgn).ok()
        } else {
            None
        };
        let (matchup, status_line, pgn_for_copy, result_badge) = match parsed {
            Some((headers, sess)) => {
                let ply_count = sess.history().len();
                let moves_count = ply_count.div_ceil(2);
                let result_str = sess
                    .outcome
                    .map(|o| o.pgn_result().to_owned())
                    .unwrap_or_else(|| headers.result.clone());
                let last_san = sess.history().last().map(|r| {
                    let mv_no = (r.ply + 1) / 2;
                    if r.color == chess_core::Color::White {
                        format!("{mv_no}. {}", r.san)
                    } else {
                        format!("{mv_no}... {}", r.san)
                    }
                });
                let summary = chess.alt.clone().unwrap_or_else(|| match last_san {
                    Some(san) => format!("Last: {san} · {moves_count} move(s)"),
                    None => format!("Ready · {} side to move", "White"),
                });
                (
                    format!("{} vs {}", headers.white, headers.black),
                    summary,
                    chess.pgn.clone(),
                    result_str,
                )
            }
            None => (
                "Chess Match".to_owned(),
                chess
                    .alt
                    .clone()
                    .unwrap_or_else(|| "NIP-64 Chess Event".to_owned()),
                chess.pgn.clone(),
                "*".to_owned(),
            ),
        };

        let st_open = store.clone();
        let chess_open = chess.clone();
        let author_open = msg.author.clone();
        let own_open = msg.own;
        let has_pgn = !pgn_for_copy.trim().is_empty();

        div()
            .mt_1()
            .max_w(px(420.0))
            .p_3()
            .rounded(p.scaled_radius(rems(0.75)))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .w_full()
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
                            .child(
                                ChessPieceIcon::new(
                                    chess_core::Color::White,
                                    chess_core::Piece::Knight,
                                )
                                .piece_style(PieceStyle::Sculpted)
                                .size(px(22.0)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .truncate()
                                    .child(matchup),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(Badge::new(result_badge).variant(BadgeVariant::Outline))
                            .child(Badge::new("NIP-64 · kind 64").variant(BadgeVariant::Secondary)),
                    ),
            )
            .child(div().text_xs().text_color(p.muted).child(status_line))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Button::new(
                            SharedString::from(format!("chess-card-open-{ix}")),
                            "Open on Board",
                        )
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Default)
                        .icon(Lucide::Play)
                        .on_click(move |_, _, cx| {
                            st_open.update(cx, |s, cx| {
                                if let Some(room) = s.app.state.selected.clone() {
                                    s.open_chess_from_nip64(
                                        room,
                                        &chess_open,
                                        &author_open,
                                        own_open,
                                        cx,
                                    );
                                }
                            });
                        }),
                    )
                    .when(has_pgn, |d| {
                        let copy_pgn = pgn_for_copy.clone();
                        d.child(
                            Button::new(
                                SharedString::from(format!("chess-card-pgn-{ix}")),
                                "Copy PGN",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::Copy)
                            .on_click(move |_, _, cx| {
                                copy_with_toast("NIP-64 PGN", copy_pgn.clone(), cx);
                            }),
                        )
                    }),
            )
            .into_any_element()
    });

    // Reactions strip: renders custom emoji & shrunk GIF images inside reaction pills when present,
    // or standard Unicode reaction pills. All reaction pills display who reacted via tooltip and
    // toggle/undo the reaction on click.
    let reactions_el: Option<gpui::AnyElement> = (!msg.reactions.is_empty()).then(|| {
        let mut resolved_reaction_imgs: Vec<Option<Arc<gpui::RenderImage>>> =
            Vec::with_capacity(msg.reactions.len());
        {
            let s = store.read(cx);
            for r in &msg.reactions {
                let sc = r.key.trim().trim_start_matches(':').trim_end_matches(':');
                let pic_opt = (!sc.is_empty())
                    .then(|| {
                        msg.inline_emojis
                            .iter()
                            .find(|(k, _)| k == sc)
                            .map(|(_, pic)| pic)
                            .or_else(|| {
                                s.app
                                    .state
                                    .cordn
                                    .as_ref()
                                    .and_then(|snap| snap.custom_emoji_pictures.get(sc))
                            })
                    })
                    .flatten();
                let ri = pic_opt.and_then(|pic| s.images.get_picture(pic));
                resolved_reaction_imgs.push(ri);
            }
        }

        let rx_item = msg.item.clone();
        div()
            .mt_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(
                msg.reactions
                    .iter()
                    .zip(resolved_reaction_imgs)
                    .enumerate()
                    .map(|(rix, (r, ri_opt))| {
                        let st_rx = store.clone();
                        let it = rx_item.clone();
                        let key = r.key.clone();
                        let mine = r.mine;
                        let tip_rx = format_reaction_tooltip(&r.key, r.count, &r.authors);
                        attach_tooltip(
                            div()
                                .id(SharedString::from(format!("msg-rx-{ix}-{rix}")))
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(if mine {
                                    p.accent.opacity(0.18)
                                } else {
                                    p.sunken
                                })
                                .border_1()
                                .border_color(if mine { p.accent } else { p.line })
                                .hover(move |st| st.bg(p.hover))
                                .flex()
                                .items_center()
                                .gap_1()
                                .cursor(CursorStyle::PointingHand)
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_rx.update(cx, |s, cx| {
                                        s.dispatch(
                                            Action::React {
                                                item: it.clone(),
                                                key: key.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                })
                                .child(match ri_opt {
                                    Some(ri) => img(ri)
                                        .id(SharedString::from(format!("rx-img-{ix}-{rix}")))
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .object_fit(gpui::ObjectFit::Contain)
                                        .into_any_element(),
                                    None => div()
                                        .text_xs()
                                        .text_color(p.text)
                                        .child(r.key.clone())
                                        .into_any_element(),
                                })
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if mine { p.accent } else { p.secondary })
                                        .child(r.count.to_string()),
                                ),
                            SharedString::from(format!("tip-rx-{ix}-{rix}")),
                            tip_rx,
                        )
                    }),
            )
            .into_any_element()
    });

    // Delivery pill
    let delivery_el: Option<gpui::AnyElement> = match msg.delivery {
        Delivery::Sent => None,
        Delivery::Sending => Some(
            div()
                .text_size(px(10.5))
                .text_color(p.muted)
                .child("Sending...")
                .into_any_element(),
        ),
        Delivery::Waiting => Some(
            div()
                .text_size(px(10.5))
                .text_color(p.loud)
                .child("Queued (waiting for relay)")
                .into_any_element(),
        ),
        Delivery::Failed => {
            let st_retry = store.clone();
            let it = msg.item.clone();
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.0))
                    .text_color(p.danger)
                    .child("Failed to send")
                    .child(
                        Button::new(SharedString::from(format!("retry-send-{ix}")), "Retry")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .on_click(move |_, _, cx| {
                                st_retry
                                    .update(cx, |s, cx| s.dispatch(Action::Retry(it.clone()), cx));
                            }),
                    )
                    .into_any_element(),
            )
        }
    };

    // Row highlight
    let highlight_bg = if is_selected {
        p.accent.opacity(0.18)
    } else if is_jumped || msg.mentions_me || msg.replies_to_me {
        p.accent_soft
    } else {
        gpui::transparent_black()
    };
    let show_accent_bar = is_selected || is_jumped || msg.mentions_me || msg.replies_to_me;

    // Floating hover toolbar (quick react, emoji, reply, edit, forward, more)
    let st_rx_up = store.clone();
    let st_rx_heart = store.clone();
    let st_rx_joy = store.clone();
    let st_rx_pick = store.clone();
    let st_reply = store.clone();
    let st_edit = store.clone();
    let st_fwd = store.clone();
    let st_info = store.clone();
    let it_info = msg.item.clone();
    let it_up = msg.item.clone();
    let it_heart = msg.item.clone();
    let it_joy = msg.item.clone();
    let it_pick = msg.item.clone();
    let it_reply = msg.item.clone();
    let it_edit = msg.item.clone();
    let it_fwd = msg.item.clone();
    let downloads = if file_export_available() {
        msg.downloads()
    } else {
        Vec::new()
    };
    let has_more_menu = !msg.body.is_empty()
        || !downloads.is_empty()
        || msg.can_pin
        || msg.can_delete
        || msg.can_edit
        || msg.can_forward
        || !msg.id.is_empty();

    let mut hover_toolbar = div()
        .id(SharedString::from(format!("msg-actions-{ix}")))
        .flex()
        .invisible()
        .group_hover(SharedString::from(format!("msg-grp-{ix}")), |st| {
            st.visible()
        })
        .absolute()
        .top(px(-14.0))
        .right(px(16.0))
        .px_1()
        .py_0p5()
        .rounded(p.scaled_radius(rems(0.375)))
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .shadow_md()
        .items_center()
        .gap_0p5()
        .when(msg.can_react, |d| {
            d.child(attach_tooltip(
                div()
                    .id(SharedString::from(format!("qrx-1-{ix}")))
                    .px_1p5()
                    .py_0p5()
                    .rounded(p.scaled_radius(rems(0.25)))
                    .text_xs()
                    .hover(move |s| s.bg(p.hover))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_rx_up.update(cx, |s, cx| {
                            s.dispatch(
                                Action::React {
                                    item: it_up.clone(),
                                    key: "👍".to_owned(),
                                },
                                cx,
                            );
                        });
                    })
                    .child("👍"),
                SharedString::from(format!("tip-qrx-1-{ix}")),
                "React 👍",
            ))
            .child(attach_tooltip(
                div()
                    .id(SharedString::from(format!("qrx-2-{ix}")))
                    .px_1p5()
                    .py_0p5()
                    .rounded(p.scaled_radius(rems(0.25)))
                    .text_xs()
                    .hover(move |s| s.bg(p.hover))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_rx_heart.update(cx, |s, cx| {
                            s.dispatch(
                                Action::React {
                                    item: it_heart.clone(),
                                    key: "❤️".to_owned(),
                                },
                                cx,
                            );
                        });
                    })
                    .child("❤️"),
                SharedString::from(format!("tip-qrx-2-{ix}")),
                "React ❤️",
            ))
            .child(attach_tooltip(
                div()
                    .id(SharedString::from(format!("qrx-3-{ix}")))
                    .px_1p5()
                    .py_0p5()
                    .rounded(p.scaled_radius(rems(0.25)))
                    .text_xs()
                    .hover(move |s| s.bg(p.hover))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_rx_joy.update(cx, |s, cx| {
                            s.dispatch(
                                Action::React {
                                    item: it_joy.clone(),
                                    key: "😂".to_owned(),
                                },
                                cx,
                            );
                        });
                    })
                    .child("😂"),
                SharedString::from(format!("tip-qrx-3-{ix}")),
                "React 😂",
            ))
            .child(div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(p.line))
            .child(icon_btn(
                SharedString::from(format!("qrx-pick-{ix}")),
                Lucide::SmilePlus,
                "Add Reaction",
                false,
                Side::Top,
                &p,
                move |_, cx| {
                    st_rx_pick.update(cx, |s, cx| {
                        s.emoji_picker = Some(EmojiTarget::Reaction(it_pick.clone()));
                        cx.notify();
                    });
                },
            ))
        })
        .when(msg.can_reply, |d| {
            d.child(icon_btn(
                SharedString::from(format!("act-reply-{ix}")),
                Lucide::Reply,
                "Reply",
                false,
                Side::Top,
                &p,
                move |_, cx| {
                    st_reply.update(cx, |s, cx| s.dispatch(Action::Reply(it_reply.clone()), cx));
                },
            ))
        });

    if has_more_menu {
        let mut more_menu = DropdownMenu::new(SharedString::from(format!("act-more-menu-{ix}")))
            .align(Align::End)
            .trigger(attach_tooltip(
                div()
                    .id(SharedString::from(format!("act-more-btn-{ix}")))
                    .w(px(if cfg!(target_os = "android") {
                        crate::ui::views::common::TOUCH_ICON_BTN_PX
                    } else {
                        28.0
                    }))
                    .h(px(if cfg!(target_os = "android") {
                        crate::ui::views::common::TOUCH_ICON_BTN_PX
                    } else {
                        28.0
                    }))
                    .rounded(p.scaled_radius(rems(0.375)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |st| st.bg(p.hover))
                    .child(
                        Icon::new(Lucide::MoreHorizontal)
                            .size(px(if cfg!(target_os = "android") {
                                20.0
                            } else {
                                15.5
                            }))
                            .color(p.secondary),
                    ),
                SharedString::from(format!("tip-act-more-{ix}")),
                "More Actions",
            ));
        if msg.can_edit {
            more_menu =
                more_menu.item(DropdownMenuItem::new("Edit").icon(Lucide::Pencil).on_click(
                    move |_, cx| {
                        st_edit.update(cx, |s, cx| s.dispatch(Action::Edit(it_edit.clone()), cx));
                    },
                ));
        }
        if msg.can_forward {
            more_menu = more_menu.item(
                DropdownMenuItem::new("Forward")
                    .icon(Lucide::Forward)
                    .on_click(move |_, cx| {
                        st_fwd.update(cx, |s, cx| {
                            s.dispatch(Action::StartForward(it_fwd.clone()), cx);
                        });
                    }),
            );
        }
        if !msg.id.is_empty() {
            let st_sel = store.clone();
            let id_sel = msg.id.clone();
            more_menu = more_menu.item(
                DropdownMenuItem::new(if is_selected {
                    "Deselect Message"
                } else {
                    "Select Message"
                })
                .icon(if is_selected {
                    Lucide::CheckSquare
                } else {
                    Lucide::Square
                })
                .on_click(move |_, cx| {
                    st_sel.update(cx, |s, cx| s.toggle_select_message(id_sel.clone(), cx));
                }),
            );
            more_menu = more_menu.item(DropdownMenuItem::new("Info").icon(Lucide::Info).on_click(
                move |_, cx| {
                    st_info.update(cx, |s, cx| {
                        s.message_details = Some(it_info.clone());
                        cx.notify();
                    });
                },
            ));
        }
        if !msg.body.is_empty() {
            let txt = msg.body.clone();
            more_menu = more_menu.item(
                DropdownMenuItem::new("Copy Text")
                    .icon(Lucide::Copy)
                    .on_click(move |_, cx| copy_with_toast("message text", txt.clone(), cx)),
            );
        }
        for (aix, label) in downloads {
            let st_save = store.clone();
            let save_item = msg.item.clone();
            let save_name = msg.attachments[aix].name.clone();
            more_menu = more_menu.item(
                DropdownMenuItem::new(label)
                    .icon(Lucide::Download)
                    .on_click(move |_, cx| {
                        let item_cb = save_item.clone();
                        save_file_async(
                            "Save Attachment",
                            save_name.clone(),
                            &st_save,
                            cx,
                            move |path, s, cx| {
                                s.dispatch(
                                    Action::SaveAttachment {
                                        item: item_cb,
                                        index: aix,
                                        path,
                                    },
                                    cx,
                                );
                            },
                        );
                    }),
            );
        }
        if msg.can_pin {
            let st_pin = store.clone();
            let it_pin = msg.item.clone();
            more_menu = more_menu.item(
                DropdownMenuItem::new(if msg.pinned {
                    "Unpin Message"
                } else {
                    "Pin Message"
                })
                .icon(if msg.pinned {
                    Lucide::PinOff
                } else {
                    Lucide::Pin
                })
                .on_click(move |_, cx| {
                    st_pin.update(cx, |s, cx| {
                        s.dispatch(Action::PinMessage(it_pin.clone()), cx)
                    });
                }),
            );
        }
        if msg.can_delete {
            let st_del = store.clone();
            let it_del = msg.item.clone();
            more_menu = more_menu.separator().item(
                DropdownMenuItem::new("Delete Message")
                    .icon(Lucide::Trash2)
                    .destructive(true)
                    .on_click(move |_, cx| {
                        st_del.update(cx, |s, cx| {
                            s.dispatch(Action::RequestDelete(it_del.clone()), cx);
                        });
                    }),
            );
        }
        hover_toolbar = hover_toolbar.child(more_menu);
    }

    let left_col: gpui::AnyElement = match density {
        MessageDensity::Compact => div()
            .w(px(46.0))
            .flex_shrink_0()
            .pt(px(3.0))
            .text_size(px(10.5))
            .text_color(p.faint)
            .child(msg.time.clone())
            .into_any_element(),
        MessageDensity::Cozy if show_header => div()
            .w(px(40.0))
            .flex_shrink_0()
            .pt(px(2.0))
            .child({
                let st_prof = store.clone();
                let sender_id = msg.sender.clone();
                div()
                    .id(SharedString::from(format!("msg-av-{ix}")))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_prof.update(cx, |s, cx| {
                            s.dispatch(
                                Action::ShowProfile {
                                    user: sender_id.clone(),
                                    large: false,
                                },
                                cx,
                            );
                        });
                    })
                    .child(render_avatar(
                        author_img.clone(),
                        &msg.author,
                        40.0,
                        None,
                        None,
                        p.chat,
                        &p,
                    ))
            })
            .into_any_element(),
        MessageDensity::Cozy => div().w(px(40.0)).flex_shrink_0().into_any_element(),
    };

    let author_header: Option<gpui::AnyElement> = if show_header || compact_flag {
        let st_prof = store.clone();
        let sender_id = msg.sender.clone();
        Some(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .id(SharedString::from(format!("msg-author-{ix}")))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(author_color)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_prof.update(cx, |s, cx| {
                                s.dispatch(
                                    Action::ShowProfile {
                                        user: sender_id.clone(),
                                        large: false,
                                    },
                                    cx,
                                );
                            });
                        })
                        .child(msg.author.clone()),
                )
                .when(msg.bot, |d| {
                    d.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(3.0))
                            .bg(p.accent_soft)
                            .text_color(p.accent)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(Icon::new(Lucide::Bot).size(px(10.0)).color(p.accent))
                            .child("BOT"),
                    )
                })
                .when(!compact_flag, |d| {
                    d.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.faint)
                            .child(msg.time.clone()),
                    )
                })
                .when(msg.forwarded, |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("Forwarded"),
                    )
                })
                .when(msg.pinned, |d| {
                    d.child(Icon::new(Lucide::Pin).size(px(11.0)).color(p.accent))
                })
                .into_any_element(),
        )
    } else {
        None
    };

    let row_body = if client_style == ClientStyle::Classic && !is_editing {
        let align = if msg.own {
            MessageAlign::End
        } else {
            MessageAlign::Start
        };
        let mut bubble = Bubble::new(SharedString::from(format!("msg-bubble-{ix}")))
            .variant(bubble_variant(msg.own))
            .max_w(px(540.0));
        if let Some(ref r) = msg.reply {
            bubble = bubble.reply_to(format!("@{}", r.author), r.body.clone());
        }
        let mut chess_el = chess_el;
        bubble = bubble
            .child(body_el)
            .children(embed_cards)
            .children(attachments_el)
            .children(voice_el)
            .children(poll_el)
            .children(event_el)
            .children(chess_el.take());

        let mut message_card = Message::new(SharedString::from(format!("msg-turn-{ix}")))
            .align(align)
            .header(msg.author.clone(), msg.time.clone());
        if show_header {
            message_card = message_card.avatar(render_avatar(
                author_img,
                &msg.author,
                34.0,
                None,
                None,
                p.chat,
                &p,
            ));
        }
        if let Some(rx) = reactions_el {
            message_card = message_card.footer(rx);
        }

        div()
            .id(SharedString::from(format!("msg-row-inner-{ix}")))
            .group(SharedString::from(format!("msg-grp-{ix}")))
            .relative()
            .w_full()
            .px_4()
            .py_1p5()
            .bg(highlight_bg)
            .hover(move |s| s.bg(p.row_hover))
            .flex()
            .flex_col()
            .min_w_0()
            .child(message_card.child(bubble))
            .children(delivery_el)
            .child(hover_toolbar)
    } else {
        div()
            .id(SharedString::from(format!("msg-row-inner-{ix}")))
            .group(SharedString::from(format!("msg-grp-{ix}")))
            .relative()
            .w_full()
            .px_4()
            .pt(px(if show_header { 8.0 } else { 2.0 }))
            .pb(px(2.0))
            .bg(highlight_bg)
            .hover(move |s| s.bg(p.row_hover))
            .when(show_accent_bar, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.0))
                        .bg(p.accent),
                )
            })
            .flex()
            .flex_col()
            .min_w_0()
            .children(reply_el)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(left_col)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .children(author_header)
                            .child(body_el)
                            .children(embed_cards)
                            .children(attachments_el)
                            .children(voice_el)
                            .children(poll_el)
                            .children(event_el)
                            .children(chess_el)
                            .children(reactions_el)
                            .children(delivery_el),
                    ),
            )
            .child(hover_toolbar)
    };

    // Right-click context menu
    let mut ctx_menu = ContextMenu::new(SharedString::from(format!("msg-ctx-{ix}")))
        .full_width(true)
        .trigger(row_body);

    if msg.can_reply {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.item(DropdownMenuItem::new("Reply").icon(Lucide::Reply).on_click(
            move |_, cx| st.update(cx, |s, cx| s.dispatch(Action::Reply(it.clone()), cx)),
        ));
    }
    if msg.can_edit {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new("Edit Message")
                .icon(Lucide::Pencil)
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| s.dispatch(Action::Edit(it.clone()), cx))
                }),
        );
    }
    if msg.can_react {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new("Add Reaction")
                .icon(Lucide::SmilePlus)
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| {
                        s.emoji_picker = Some(EmojiTarget::Reaction(it.clone()));
                        cx.notify();
                    });
                }),
        );
    }
    if msg.can_pin {
        let st = store.clone();
        let it = msg.item.clone();
        let label = if msg.pinned {
            "Unpin Message"
        } else {
            "Pin Message"
        };
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new(label)
                .icon(if msg.pinned {
                    Lucide::PinOff
                } else {
                    Lucide::Pin
                })
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| s.dispatch(Action::PinMessage(it.clone()), cx));
                }),
        );
    }
    if msg.can_forward {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new("Forward")
                .icon(Lucide::Send)
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| s.dispatch(Action::StartForward(it.clone()), cx));
                }),
        );
    }
    if !msg.body.is_empty() {
        let txt = msg.body.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new("Copy Text")
                .icon(Lucide::Copy)
                .on_click(move |_, cx| copy_with_toast("message text", txt.clone(), cx)),
        );
    }
    if !msg.id.is_empty() {
        let st = store.clone();
        let id_sel = msg.id.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new(if is_selected {
                "Deselect Message"
            } else {
                "Select Message"
            })
            .icon(if is_selected {
                Lucide::CheckSquare
            } else {
                Lucide::Square
            })
            .on_click(move |_, cx| {
                st.update(cx, |s, cx| s.toggle_select_message(id_sel.clone(), cx));
            }),
        );
    }
    {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.item(
            DropdownMenuItem::new("Mark Unread")
                .icon(Lucide::EyeOff)
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| s.dispatch(Action::MarkUnread(it.clone()), cx));
                }),
        );
    }
    if msg.can_delete {
        let st = store.clone();
        let it = msg.item.clone();
        ctx_menu = ctx_menu.separator().item(
            DropdownMenuItem::new("Delete Message")
                .icon(Lucide::Trash2)
                .destructive(true)
                .on_click(move |_, cx| {
                    st.update(cx, |s, cx| {
                        s.dispatch(Action::RequestDelete(it.clone()), cx)
                    });
                }),
        );
    }

    div()
        .id(SharedString::from(format!("msg-row-{ix}")))
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .when_some(day_label, |d, label| {
            d.child(Marker::new(label).variant(MarkerVariant::Separator))
        })
        .when(is_first_unread, |d| {
            d.child(Marker::new("NEW").variant(MarkerVariant::Separator))
        })
        .child(ctx_menu)
        .into_any_element()
}

pub(crate) fn format_video_time(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub(crate) fn render_video_controls_bar(
    store: &Entity<HushroomStore>,
    id_prefix: &str,
    vid: &chat::Video,
    pos_ms: u64,
    popped_out: bool,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let duration_ms = vid.duration_ms;
    let shown_ms = match duration_ms {
        Some(dur) if vid.ended => dur,
        Some(dur) => pos_ms.min(dur),
        None => pos_ms,
    };
    let time_label = match duration_ms {
        Some(dur) => format!(
            "{} / {}",
            format_video_time(shown_ms),
            format_video_time(dur)
        ),
        None => format_video_time(shown_ms),
    };

    let playing = vid.playing;
    let muted = vid.muted;
    let st_play = store.clone();
    let st_mute = store.clone();
    let st_pop = store.clone();
    let st_stop = store.clone();

    let slider_el = duration_ms.filter(|&d| d > 0).map(|dur| {
        let st_seek = store.clone();
        Slider::new(
            SharedString::from(format!("{id_prefix}-seek")),
            shown_ms as f32,
        )
        .min(0.0)
        .max(dur as f32)
        .step(100.0)
        .height(px(14.0))
        .accent_color(p.accent)
        .track_color(gpui::white().opacity(0.28))
        .thumb_fill(gpui::white())
        .on_change(move |val, _, cx| {
            let target_ms = val.round().max(0.0) as u64;
            st_seek.update(cx, |s, cx| {
                s.images.set_feed_frame_time("message-video", target_ms);
                s.dispatch(Action::Video(chat::VideoCommand::Seek(target_ms)), cx);
            });
        })
    });

    div()
        .id(SharedString::from(format!("{id_prefix}-bar")))
        .w_full()
        .px_2p5()
        .py_1p5()
        .bg(gpui::black().opacity(0.76))
        .flex()
        .flex_col()
        .gap_1()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .when_some(slider_el, |d, slider| d.child(slider))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-toggle")))
                                .w(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .h(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .rounded(p.scaled_radius(rems(0.375)))
                                .hover(|s| s.bg(gpui::white().opacity(0.16)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_play.update(cx, |s, cx| {
                                        s.dispatch(
                                            Action::Video(if playing {
                                                chat::VideoCommand::Pause
                                            } else {
                                                chat::VideoCommand::Play
                                            }),
                                            cx,
                                        );
                                    });
                                })
                                .child(
                                    Icon::new(if playing { Lucide::Pause } else { Lucide::Play })
                                        .size(px(13.0))
                                        .color(gpui::white()),
                                ),
                        )
                        .when(vid.sound, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("{id_prefix}-mute")))
                                    .w(px(if cfg!(target_os = "android") {
                                        crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                    } else {
                                        24.0
                                    }))
                                    .h(px(if cfg!(target_os = "android") {
                                        crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                    } else {
                                        24.0
                                    }))
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .hover(|s| s.bg(gpui::white().opacity(0.16)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        st_mute.update(cx, |s, cx| {
                                            s.dispatch(
                                                Action::Video(chat::VideoCommand::Mute(!muted)),
                                                cx,
                                            );
                                        });
                                    })
                                    .child(
                                        Icon::new(if muted {
                                            Lucide::VolumeX
                                        } else {
                                            Lucide::Volume2
                                        })
                                        .size(px(13.0))
                                        .color(gpui::white()),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .text_color(gpui::white().opacity(0.88))
                                .child(time_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-popout")))
                                .w(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .h(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .rounded(p.scaled_radius(rems(0.375)))
                                .hover(|s| s.bg(gpui::white().opacity(0.16)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_pop.update(cx, |s, cx| {
                                        s.set_video_popout(!popped_out, cx);
                                    });
                                })
                                .child(
                                    Icon::new(if popped_out {
                                        Lucide::Minimize2
                                    } else {
                                        Lucide::Maximize2
                                    })
                                    .size(px(13.0))
                                    .color(gpui::white()),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-stop")))
                                .w(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .h(px(if cfg!(target_os = "android") {
                                    crate::ui::views::common::TOUCH_ICON_BTN_PX - 8.0
                                } else {
                                    24.0
                                }))
                                .rounded(p.scaled_radius(rems(0.375)))
                                .hover(|s| s.bg(gpui::white().opacity(0.16)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_stop.update(cx, |s, cx| {
                                        s.video_popout_open = false;
                                        s.dispatch(Action::Video(chat::VideoCommand::Stop), cx);
                                    });
                                })
                                .child(Icon::new(Lucide::X).size(px(13.0)).color(gpui::white())),
                        ),
                ),
        )
        .into_any_element()
}

/// Formats a readable reaction tooltip showing who reacted (e.g. "You and Alice reacted with 👍").
pub(crate) fn format_reaction_tooltip(emoji: &str, count: usize, authors: &[String]) -> String {
    let clean_emoji = emoji.trim();
    let display_emoji = if clean_emoji.starts_with(':') && clean_emoji.ends_with(':') {
        clean_emoji.to_owned()
    } else if clean_emoji
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        format!(":{clean_emoji}:")
    } else {
        clean_emoji.to_owned()
    };

    if authors.is_empty() {
        if count <= 1 {
            format!("{display_emoji} (1)")
        } else {
            format!("{display_emoji} ({count})")
        }
    } else if authors.len() == 1 && count <= 1 {
        format!("{} reacted with {display_emoji}", authors[0])
    } else if authors.len() == 2 && count <= 2 {
        format!(
            "{} and {} reacted with {display_emoji}",
            authors[0], authors[1]
        )
    } else if authors.len() == 3 && count <= 3 {
        format!(
            "{}, {}, and {} reacted with {display_emoji}",
            authors[0], authors[1], authors[2]
        )
    } else {
        let remaining = count.saturating_sub(3).max(authors.len().saturating_sub(3));
        let others = if remaining == 1 {
            "1 other".to_owned()
        } else {
            format!("{remaining} others")
        };
        format!(
            "{}, {}, {}, and {others} reacted with {display_emoji}",
            authors[0], authors[1], authors[2]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_message_over_six_hundred_characters_collapses_and_only_while_on() {
        let at_limit = "a".repeat(COLLAPSE_CHARS);
        assert!(!collapses(&at_limit, true));
        let over = "a".repeat(COLLAPSE_CHARS + 1);
        assert!(collapses(&over, true));
        assert!(!collapses(&over, false));
        // Characters count, not bytes: 600 of "é" are 1200 bytes.
        assert!(!collapses(&"é".repeat(COLLAPSE_CHARS), true));
        assert!(collapses(&"é".repeat(COLLAPSE_CHARS + 1), true));
        assert!(!collapses("", true));
    }

    #[test]
    fn test_format_reaction_tooltip() {
        // Empty authors
        assert_eq!(format_reaction_tooltip("👍", 1, &[]), "👍 (1)");
        assert_eq!(format_reaction_tooltip("👍", 5, &[]), "👍 (5)");

        // 1 author
        assert_eq!(
            format_reaction_tooltip("👍", 1, &["Alice".into()]),
            "Alice reacted with 👍"
        );
        assert_eq!(
            format_reaction_tooltip(":pepe:", 1, &["You".into()]),
            "You reacted with :pepe:"
        );
        assert_eq!(
            format_reaction_tooltip("pepe", 1, &["You".into()]),
            "You reacted with :pepe:"
        );

        // 2 authors
        assert_eq!(
            format_reaction_tooltip("🔥", 2, &["You".into(), "Bob".into()]),
            "You and Bob reacted with 🔥"
        );

        // 3 authors
        assert_eq!(
            format_reaction_tooltip("🎉", 3, &["You".into(), "Alice".into(), "Bob".into()]),
            "You, Alice, and Bob reacted with 🎉"
        );

        // 4+ authors
        assert_eq!(
            format_reaction_tooltip(
                "❤️",
                4,
                &["You".into(), "Alice".into(), "Bob".into(), "Charlie".into()]
            ),
            "You, Alice, Bob, and 1 other reacted with ❤️"
        );
        assert_eq!(
            format_reaction_tooltip("❤️", 6, &["You".into(), "Alice".into(), "Bob".into()]),
            "You, Alice, Bob, and 3 others reacted with ❤️"
        );
    }
}
