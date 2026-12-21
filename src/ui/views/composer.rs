//! Bottom Composer: external drag-drop uploads, reply banner with `@ON/@OFF` ping,
//! staged thumbnails/spoilers + Shrink Inline (`:emoji:`) toggle for GIFs/images,
//! `@mention` & `:shortcode:` autocomplete popup (showing frequent custom emojis on `:`),
//! multiline `InputState` (`Enter` sends or adds a line as Settings → Messages says, `Shift+Enter`
//! inserts newline and expands, `Ctrl+Enter`/`⌘+Enter` always sends,
//! `Up` edits last or navigates lines, `Ctrl+V` smart paste), Git/Code snippet quick-insert
//! popover, and 3-tab Expression Picker (`Emoji`, `Stickers`, `GIFs`).

use std::sync::Arc;

use kit::core::ActiveTheme;
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, Side};
use kit::scroll::SmoothScrollViewport;
use kit::text::{Input, ensure_input_keybindings};
use kit::ui::{Button, ButtonSize, ButtonVariant, Popover, Text, toast_error, toast_success};
use gpui::{rems, 
    App, Context, CursorStyle, Entity, EntityInputHandler, ExternalPaths, FontWeight, Global,
    KeyBinding, KeyDownEvent, MouseButton, RenderImage, Role, SharedString, Window, div, img,
    prelude::*, px,
};
use hushroom_core::{
    application::{Action, Compose},
    chat, mention,
};

use crate::ui::{
    emoji_catalog::{self, EmojiEntry},
    store::{EmojiTarget, ExpressionTab, HushroomStore},
    theme::HushroomPalette,
    views::common::{attach_tooltip, icon_btn, pick_files_async},
    views::staged_caption::CaptionEditor,
};

gpui::actions!(
    hushroom_composer,
    [
        ComposerSubmit,
        ComposerSend,
        ComposerNewline,
        ComposerUp,
        ComposerDown,
        ComposerTab,
        ComposerPaste,
        ComposerEscape,
    ]
);

struct ComposerBindingsInitialized;
impl Global for ComposerBindingsInitialized {}

/// Compact category icons for the Emoji picker so all 9 tabs (Custom + 8 Unicode categories)
/// fit cleanly on a single row without clipping past Travel.
const EMOJI_CATEGORY_TABS: &[(&str, &str)] = &[
    ("✨", "Custom & Frequent"),
    ("😀", "Smileys & People"),
    ("🐻", "Animals & Nature"),
    ("🍔", "Food & Drink"),
    ("✈️", "Travel & Places"),
    ("⚽", "Activities"),
    ("💡", "Objects"),
    ("🔣", "Symbols"),
    ("🏁", "Flags"),
];

#[derive(Clone)]
enum ColonCandidate {
    Custom {
        shortcode: String,
        picture: Option<Arc<RenderImage>>,
        kind_label: &'static str,
    },
    Unicode {
        shortcode: String,
        glyph: String,
    },
}

/// Registers higher-precedence keybindings for the multiline chat composer (`HushroomChatComposer > AnthosInput`)
/// and inline message editor (`HushroomEditInput > AnthosInput`): bare `Enter` submits or adds a line as
/// [`EnterKey`](crate::ui::layout_prefs::EnterKey) says, `Shift+Enter` inserts a newline (`\n`), and
/// `Ctrl+Enter` or `⌘+Enter` always submits.
pub fn ensure_composer_keybindings(cx: &mut App) {
    ensure_input_keybindings(cx);
    if cx.has_global::<ComposerBindingsInitialized>() {
        return;
    }
    cx.set_global(ComposerBindingsInitialized);

    cx.bind_keys([
        KeyBinding::new(
            "enter",
            ComposerSubmit,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "shift-enter",
            ComposerNewline,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "ctrl-enter",
            ComposerSend,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "cmd-enter",
            ComposerSend,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new("up", ComposerUp, Some("HushroomChatComposer > AnthosInput")),
        KeyBinding::new(
            "down",
            ComposerDown,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "tab",
            ComposerTab,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "ctrl-v",
            ComposerPaste,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "cmd-v",
            ComposerPaste,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "escape",
            ComposerEscape,
            Some("HushroomChatComposer > AnthosInput"),
        ),
        KeyBinding::new(
            "enter",
            ComposerSubmit,
            Some("HushroomEditInput > AnthosInput"),
        ),
        KeyBinding::new(
            "shift-enter",
            ComposerNewline,
            Some("HushroomEditInput > AnthosInput"),
        ),
        KeyBinding::new(
            "ctrl-enter",
            ComposerSend,
            Some("HushroomEditInput > AnthosInput"),
        ),
        KeyBinding::new(
            "cmd-enter",
            ComposerSend,
            Some("HushroomEditInput > AnthosInput"),
        ),
        KeyBinding::new(
            "escape",
            ComposerEscape,
            Some("HushroomEditInput > AnthosInput"),
        ),
    ]);
}

/// Stages files dropped on the chat for the next message, or says why
/// they can't go with it. The whole chat column takes drops, not only the
/// composer, so a file needn't land exactly on the text box.
pub(crate) fn stage_dropped(store: &Entity<HushroomStore>, paths: &ExternalPaths, cx: &mut App) {
    let files: Vec<_> = paths.paths().to_vec();
    store.update(cx, |s, cx| {
        if let Some(refusal) = s.app.state.drop_refusal(&files) {
            toast_error(refusal.title(), Some(refusal.help()), cx);
            return;
        }
        s.dispatch(Action::Stage(files), cx);
    });
}

pub fn render_composer(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    ensure_composer_keybindings(cx);
    let p = cx.global::<HushroomPalette>().clone();
    let emoji_cat_state = window.use_keyed_state("emoji-picker-cat", cx, |_, _| 0usize);
    let emoji_cat_idx = *emoji_cat_state.read(cx);

    let (
        selected_room,
        can_write,
        can_send,
        can_attach,
        can_polls,
        compose_mode,
        staged,
        typing_line,
        mention_suggestions,
        mention_query,
        emoji_picker,
        expression_tab,
        gif_shrink_inline,
        add_custom_emoji_open,
        code_snippet_open,
        composer_plus_open,
        emoji_list,
        emoji_search_input,
        custom_emoji_shortcode_input,
        custom_emoji_url_input,
        composer_input,
        composer_scroll,
        autocomplete_idx,
        emoji_scroll,
    ) = {
        let s = store.read(cx);
        (
            s.app.state.selected_room().cloned(),
            s.app.state.can_write(),
            s.app.state.can_send(),
            s.app.state.can_attach(),
            s.app.can_create_polls(),
            s.app.state.compose().cloned(),
            s.app.state.staged().to_vec(),
            s.app.state.typing_line(),
            s.app.state.mention_suggestions(),
            s.app.state.mention_query.clone(),
            s.emoji_picker.clone(),
            s.expression_tab,
            s.gif_shrink_inline,
            s.add_custom_emoji_open,
            s.code_snippet_open,
            s.composer_plus_open,
            s.emoji_list.clone(),
            s.emoji_search_input.clone(),
            s.custom_emoji_shortcode_input.clone(),
            s.custom_emoji_url_input.clone(),
            s.composer_input.clone(),
            s.composer_scroll.clone(),
            s.autocomplete_idx,
            s.emoji_scroll.clone(),
        )
    };

    let Some(room) = selected_room else {
        return div().into_any_element();
    };

    if room.locked || room.read_only || !can_write {
        return div()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .pb_2()
            .pt_1()
            .child(
                div()
                    .w_full()
                    .min_h(px(54.0))
                    .px_3()
                    .py_2p5()
                    .rounded(p.scaled_radius(rems(0.5)))
                    .bg(p.sunken)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(p.muted)
                    .child("You do not have permission to send messages in this conversation."),
            )
            .into_any_element();
    }

    // `:shortcode:` inline autocomplete check at cursor position (triggers immediately on `:`)
    let (current_text, cursor_pos, visual_rows, newline_rows) = {
        let inp = composer_input.read(cx);
        let txt = inp.content.to_string();
        let cur = inp.cursor_offset().min(txt.len());
        let nl = txt.split('\n').count();
        (txt, cur, inp.visual_row_count, nl)
    };
    let total_rows = visual_rows.max(newline_rows).max(1);
    let colon_query = active_colon_query(&current_text, cursor_pos);
    let colon_candidates: Vec<ColonCandidate> = colon_query
        .as_deref()
        .map(|q| build_colon_candidates(store.read(cx), q, 8))
        .unwrap_or_default();

    let autocomplete_bar: Option<gpui::AnyElement> = if !mention_suggestions.is_empty() {
        let mut rows = Vec::new();
        for (ix, cand) in mention_suggestions.iter().enumerate() {
            let active = ix == autocomplete_idx.min(mention_suggestions.len().saturating_sub(1));
            let st_pick = store.clone();
            let mention_insert = format!("{}{} ", cand.sigil(), cand.name);
            rows.push(
                div()
                    .id(SharedString::from(format!("ac-ment-{ix}")))
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .bg(if active {
                        p.active
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(move |st| st.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        st_pick.update(cx, |s, cx| {
                            apply_mention_insertion(s, &mention_insert, cx);
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(format!("{}{}", cand.sigil(), cand.name)),
                            )
                            .when_some(cand.username.clone(), |d, u| {
                                d.child(
                                    div()
                                        .max_w(px(280.0))
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(p.muted)
                                        .child(u),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.faint)
                            .child("Tab / Enter"),
                    )
                    .into_any_element(),
            );
        }
        Some(
            div()
                .w_full()
                .mb_1()
                .p_1p5()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.panel)
                .border_1()
                .border_color(p.line)
                .shadow_md()
                .flex()
                .flex_col()
                .gap_0p5()
                .children(rows)
                .into_any_element(),
        )
    } else if !colon_candidates.is_empty() {
        let is_empty_colon = colon_query.as_deref().is_some_and(str::is_empty);
        let mut rows = Vec::new();
        rows.push(
            div()
                .w_full()
                .px_2()
                .py_0p5()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.muted)
                        .child(if is_empty_colon {
                            "FREQUENTLY USED CUSTOM EMOJIS & STICKERS"
                        } else {
                            "MATCHING CUSTOM EMOJIS, STICKERS & SHORTCODES"
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(p.faint)
                        .child("Tab or Enter to insert"),
                )
                .into_any_element(),
        );
        for (ix, cand) in colon_candidates.iter().enumerate() {
            let active = ix == autocomplete_idx.min(colon_candidates.len().saturating_sub(1));
            let st_pick = store.clone();
            match cand {
                ColonCandidate::Custom {
                    shortcode,
                    picture,
                    kind_label,
                } => {
                    let sc_clone = shortcode.clone();
                    let insert_token = format!(":{shortcode}:");
                    let preview_el: gpui::AnyElement = match picture {
                        Some(ri) => img(ri.clone())
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(p.scaled_radius(rems(0.25)))
                            .object_fit(gpui::ObjectFit::Contain)
                            .into_any_element(),
                        None => Icon::new(Lucide::Sparkles)
                            .size(px(15.0))
                            .color(p.accent)
                            .into_any_element(),
                    };
                    rows.push(
                        div()
                            .id(SharedString::from(format!("ac-emoji-{ix}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded(p.scaled_radius(rems(0.375)))
                            .bg(if active {
                                p.active
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(move |st| st.bg(p.hover))
                            .flex()
                            .items_center()
                            .justify_between()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                st_pick.update(cx, |s, cx| {
                                    s.record_custom_emoji_use(&sc_clone);
                                    apply_colon_emoji_insertion(s, &insert_token, cx);
                                });
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(preview_el)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(format!(":{shortcode}:")),
                                    ),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(p.scaled_radius(rems(0.25)))
                                    .bg(p.sunken)
                                    .text_size(px(10.0))
                                    .text_color(p.accent)
                                    .child(*kind_label),
                            )
                            .into_any_element(),
                    );
                }
                ColonCandidate::Unicode { shortcode, glyph } => {
                    let glyph_clone = glyph.clone();
                    rows.push(
                        div()
                            .id(SharedString::from(format!("ac-emoji-{ix}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded(p.scaled_radius(rems(0.375)))
                            .bg(if active {
                                p.active
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(move |st| st.bg(p.hover))
                            .flex()
                            .items_center()
                            .justify_between()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                st_pick.update(cx, |s, cx| {
                                    apply_colon_emoji_insertion(s, &glyph_clone, cx);
                                });
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_sm().child(glyph.clone()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(format!(":{shortcode}:")),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        Some(
            div()
                .w_full()
                .mb_1()
                .p_1p5()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.panel)
                .border_1()
                .border_color(p.line)
                .shadow_md()
                .flex()
                .flex_col()
                .gap_0p5()
                .children(rows)
                .into_any_element(),
        )
    } else {
        None
    };

    // Reply bar
    let has_reply = compose_mode.is_some();
    let reply_banner: Option<gpui::AnyElement> =
        compose_mode.map(|Compose::Reply { author, body, ping, .. }| {
            let st_ping = store.clone();
            let st_cancel = store.clone();
            div()
                .w_full()
                .px_3()
                .py_1p5()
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
                        .text_xs()
                        .child(div().text_color(p.muted).child("Replying to"))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.accent)
                                .child(author),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.secondary)
                                .child(body),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new("reply-ping-toggle", if ping { "@ON" } else { "@OFF" })
                                .size(ButtonSize::Xs)
                                .variant(if ping {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Ghost
                                })
                                .on_click(move |_, _, cx| {
                                    st_ping.update(cx, |s, cx| {
                                        s.dispatch(Action::ToggleReplyPing, cx);
                                    });
                                }),
                        )
                        .child(icon_btn(
                            "reply-cancel-btn",
                            Lucide::X,
                            "Cancel Reply",
                            false,
                            Side::Top,
                            &p,
                            move |_, cx| {
                                st_cancel.update(cx, |s, cx| {
                                    s.dispatch(Action::CancelCompose, cx);
                                });
                            },
                        )),
                )
                .into_any_element()
        });

    // Staged files shelf (with "Shrink Inline (:emoji:)" toggle button for GIFs & images!)
    // Clicking a file opens its caption under the shelf.
    let caption_editor = CaptionEditor::get(store, window, cx);
    let draft_captions = chat::draft_caption_index(&staged);
    let staged_shelf: Option<gpui::AnyElement> = (!staged.is_empty()).then(|| {
        let cards: Vec<gpui::AnyElement> = staged
            .iter()
            .enumerate()
            .map(|(six, stg)| {
                let thumb = if stg.image {
                    store.read(cx).images.staged_thumbnail(&stg.path)
                } else {
                    None
                };
                let st_sp = store.clone();
                let st_shrink = store.clone();
                let st_rm = store.clone();
                let is_shrunk = stg.shrink_inline;
                let caption = if is_shrunk {
                    String::new()
                } else if draft_captions == Some(six) {
                    current_text.trim().to_owned()
                } else {
                    stg.caption.trim().to_owned()
                };
                let (st_cap, cap_editor, cap_room, cap_path) = (
                    store.clone(),
                    caption_editor.clone(),
                    room.id.clone(),
                    stg.path.clone(),
                );
                div()
                    .id(SharedString::from(format!("staged-card-{six}")))
                    .when(!is_shrunk, |card| {
                        card.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            cap_editor.open(&st_cap, &cap_room, cap_path.clone(), window, cx);
                        })
                    })
                    .w(px(192.0))
                    .p_2()
                    .rounded(p.scaled_radius(rems(0.5)))
                    .bg(p.panel)
                    .border_1()
                    .border_color(if is_shrunk { p.accent } else { p.line })
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .w_full()
                            .h(px(84.0))
                            .rounded(p.scaled_radius(rems(0.375)))
                            .bg(p.sunken)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .child(match thumb {
                                Some(ri) => img(ri)
                                    .when(is_shrunk, |i| {
                                        i.w(px(36.0))
                                            .h(px(36.0))
                                            .object_fit(gpui::ObjectFit::Contain)
                                    })
                                    .when(!is_shrunk, |i| {
                                        i.size_full().object_fit(gpui::ObjectFit::Cover)
                                    })
                                    .into_any_element(),
                                None => Icon::new(Lucide::File)
                                    .size(px(28.0))
                                    .color(p.muted)
                                    .into_any_element(),
                            })
                            .when(is_shrunk, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(p.scaled_radius(rems(0.25)))
                                        .bg(p.accent.opacity(0.18))
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.accent)
                                        .child("Inline :emoji: size"),
                                )
                            }),
                    )
                    .when(stg.image, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("staged-shrink-btn-{six}")))
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded(p.scaled_radius(rems(0.375)))
                                .bg(if is_shrunk {
                                    p.accent.opacity(0.18)
                                } else {
                                    p.sunken
                                })
                                .border_1()
                                .border_color(if is_shrunk { p.accent } else { p.line })
                                .hover(move |st| st.bg(p.hover))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    st_shrink.update(cx, |s, cx| {
                                        s.dispatch(Action::ToggleShrinkInline(six), cx);
                                    });
                                })
                                .child(
                                    Icon::new(if is_shrunk {
                                        Lucide::Maximize2
                                    } else {
                                        Lucide::Minimize2
                                    })
                                    .size(px(12.0))
                                    .color(if is_shrunk { p.accent } else { p.secondary }),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_shrunk { p.accent } else { p.secondary })
                                        .child(if is_shrunk {
                                            "Shrunk Inline (Click for Full)"
                                        } else {
                                            "Shrink Inline (:emoji:)"
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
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
                                            .child(stg.name.clone()),
                                    )
                                    .child(if caption.is_empty() {
                                        Text::metric(chat::file_size(stg.size))
                                            .text_size(px(10.0))
                                            .color(p.muted)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .child(
                                                Icon::new(Lucide::Captions)
                                                    .size(px(11.0))
                                                    .color(p.accent),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .italic()
                                                    .text_size(px(10.5))
                                                    .text_color(p.secondary)
                                                    .child(caption.replace('\n', " ")),
                                            )
                                            .into_any_element()
                                    }),
                            )
                            .child(icon_btn(
                                SharedString::from(format!("staged-sp-{six}")),
                                if stg.spoiler {
                                    Lucide::EyeOff
                                } else {
                                    Lucide::Eye
                                },
                                "Mark as Spoiler",
                                stg.spoiler,
                                Side::Top,
                                &p,
                                move |_, cx| {
                                    st_sp.update(cx, |s, cx| {
                                        s.dispatch(Action::ToggleSpoiler(six), cx);
                                    });
                                },
                            ))
                            .child(icon_btn(
                                SharedString::from(format!("staged-rm-{six}")),
                                Lucide::Trash2,
                                "Remove",
                                false,
                                Side::Top,
                                &p,
                                move |_, cx| {
                                    st_rm.update(cx, |s, cx| {
                                        s.dispatch(Action::Unstage(six), cx);
                                    });
                                },
                            )),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .p_2()
            .bg(p.panel)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .gap_2()
            .children(cards)
            .into_any_element()
    });

    // 3-Mode Expression Picker popover content: [Emoji | Stickers | GIFs].
    // Built only while open: it walks every pack and picture, and a closed
    // picker would otherwise do that on every frame of a scroll.
    let emoji_pop_content = if emoji_picker.is_some() {
        build_expression_picker_popover(
            store,
            &p,
            emoji_picker.clone(),
            expression_tab,
            gif_shrink_inline,
            add_custom_emoji_open,
            emoji_cat_idx,
            &emoji_cat_state,
            &emoji_list,
            &emoji_search_input,
            &custom_emoji_shortcode_input,
            &custom_emoji_url_input,
            &emoji_scroll,
            cx,
        )
    } else {
        div().into_any_element()
    };

    // Git & Code Snippet quick-insert popover content
    let snippet_items: &[(&str, &str, Lucide, &str, usize)] = &[
        (
            "Code Block",
            "Syntax-highlighted fenced block",
            Lucide::Code,
            "```rust\n\n```",
            4,
        ),
        (
            "Unified Diff / Patch",
            "Green/red +/- code diff viewer",
            Lucide::MessageSquareDiff,
            "```diff\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n- old_line();\n+ new_line();\n```",
            4,
        ),
        (
            "Git Commit Summary",
            "Structured commit header + diff",
            Lucide::GitCommitHorizontal,
            "commit 0000000\nAuthor: You\n\n    Describe commit changes\n",
            0,
        ),
        (
            "Git Issue Card",
            "Structured issue template",
            Lucide::CircleDot,
            "### Issue: \n- **Status:** `Open`\n- **Steps / Context:**\n  1. ",
            0,
        ),
        (
            "Pull Request / Patch",
            "PR summary with branch & diff",
            Lucide::GitPullRequest,
            "### PR: \n- **Branch:** `feature` -> `main`\n```diff\n+ \n```",
            4,
        ),
        (
            "Inline Code",
            "Monospace `code` span",
            Lucide::Terminal,
            "``",
            1,
        ),
        (
            "Spoiler Text",
            "Clickable ||hidden|| spoiler",
            Lucide::EyeOff,
            "||||",
            2,
        ),
    ];

    let store_drop = store.clone();
    let store_attach = store.clone();
    let store_thread = store.clone();
    let store_poll = store.clone();
    let in_cordn_group = room.id.starts_with("staircase:");
    let store_apps = store.clone();
    let store_send = store.clone();
    let store_emoji_toggle = store.clone();
    let store_gif_toggle = store.clone();
    let store_sticker_toggle = store.clone();
    let store_emoji_btn = store.clone();
    let store_code_enter = store.clone();
    let store_code_back = store.clone();
    let store_plus_toggle = store.clone();

    let plus_menu_row = |id_str: &'static str, icon: Lucide, label: &'static str, has_sub: bool| {
        div()
            .id(SharedString::from(id_str))
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded(p.scaled_radius(rems(0.375)))
            .cursor(CursorStyle::PointingHand)
            .hover(move |s| s.bg(p.hover))
            .flex()
            .items_center()
            .gap_2p5()
            .child(Icon::new(icon).size(px(16.0)).color(p.muted))
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(label),
            )
            .when(has_sub, |d| {
                d.child(Icon::new(Lucide::ArrowRight).size(px(14.0)).color(p.muted))
            })
    };

    let plus_pop_content = if code_snippet_open {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("plus-code-back")
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        store_code_back.update(cx, |s, cx| {
                            s.code_snippet_open = false;
                            cx.notify();
                        });
                    })
                    .child(Icon::new(Lucide::ArrowLeft).size(px(14.0)).color(p.muted))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child("Back"),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child("Insert Markdown & Git Component"),
            )
            .children(snippet_items.iter().enumerate().map(
                |(six, &(title, desc, ic, snip, back))| {
                    let st_ins = store.clone();
                    let snip_str = snip.to_owned();
                    div()
                        .id(SharedString::from(format!("code-snip-item-{six}")))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(p.hover))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_ins.update(cx, |s, cx| {
                                s.composer_plus_open = false;
                                s.code_snippet_open = false;
                                s.insert_composer_snippet(&snip_str, back, cx);
                                let fh = s.composer_input.read(cx).focus_handle.clone();
                                window.focus(&fh, cx);
                            });
                        })
                        .child(Icon::new(ic).size(px(15.0)).color(p.accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(div().text_size(px(10.5)).text_color(p.muted).child(desc)),
                        )
                },
            ))
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_0p5()
            .when(can_attach, |d| {
                let st = store_attach.clone();
                d.child(
                    plus_menu_row("plus-menu-upload", Lucide::Upload, "Upload a File", false)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st.update(cx, |s, cx| {
                                s.composer_plus_open = false;
                                cx.notify();
                            });
                            pick_files_async("Attach Files", &st, cx, |paths, s, cx| {
                                s.dispatch(Action::Stage(paths), cx);
                            });
                        }),
                )
            })
            .child(
                plus_menu_row("plus-menu-thread", Lucide::MessageSquare, "Create Thread", false)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        store_thread.update(cx, |s, cx| {
                            s.composer_plus_open = false;
                            s.insert_composer_snippet("### 🧵 Thread: \n", 1, cx);
                            let fh = s.composer_input.read(cx).focus_handle.clone();
                            window.focus(&fh, cx);
                        });
                    }),
            )
            .when(can_polls, |d| {
                let st = store_poll.clone();
                d.child(
                    plus_menu_row("plus-menu-poll", Lucide::ChartBar, "Create Poll", false)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st.update(cx, |s, cx| {
                                s.composer_plus_open = false;
                                s.dispatch(Action::OpenPollDraft, cx);
                            });
                        }),
                )
            })
            // A calendar event, in a group.
            .when(can_polls && in_cordn_group, |d| {
                let st = store_poll.clone();
                d.child(
                    plus_menu_row("plus-menu-event", Lucide::CalendarDays, "New Event", false)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st.update(cx, |s, cx| {
                                if let Some(room) = s.app.state.selected.clone() {
                                    s.open_event_form(room, None, cx);
                                }
                            });
                        }),
                )
            })
            .child(
                plus_menu_row("plus-menu-apps", Lucide::LayoutGrid, "Use Apps", false)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        store_apps.update(cx, |s, cx| {
                            s.composer_plus_open = false;
                            s.open_activities_modal(None, cx);
                        });
                    }),
            )
            .child(
                plus_menu_row("plus-menu-code", Lucide::Code, "Code, Git & Diff", true)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        store_code_enter.update(cx, |s, cx| {
                            s.composer_plus_open = true;
                            s.code_snippet_open = true;
                            cx.notify();
                        });
                    }),
            )
    };

    let ac_count = if !mention_suggestions.is_empty() {
        mention_suggestions.len()
    } else {
        colon_candidates.len()
    };

    let outer_r = cx.theme().control_radius(cx.theme().radius_lg());
    let inner_r = cx.theme().concentric_radius(outer_r, px(4.0));
    let ring_color = cx.theme().ring;
    let is_focused = composer_input.read(cx).focus_handle.is_focused(window);
    let emoji_open = emoji_picker.is_some();

    let st_submit = store.clone();
    let ci_enter = composer_input.clone();
    let st_send = store.clone();
    let st_newline = store.clone();
    let ci_newline = composer_input.clone();
    let st_up = store.clone();
    let ci_up = composer_input.clone();
    let mq_up = mention_query.clone();
    let st_down = store.clone();
    let st_tab = store.clone();
    let st_paste = store.clone();
    let st_esc = store.clone();
    let ci_focus = composer_input.clone();
    let ci_fallback_keys = composer_input.clone();
    let st_fallback_keys = store.clone();

    let input_canvas: gpui::AnyElement = if total_rows > 7 {
        div()
            .w_full()
            .h(px(140.0))
            .flex()
            .flex_col()
            .child(
                SmoothScrollViewport::new("composer-input-scroll-vp", &composer_scroll)
                    .child(div().w_full().pr_1().flex().flex_col().child(composer_input)),
            )
            .into_any_element()
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(composer_input)
            .into_any_element()
    };

    // Where Enter adds a line, how to send shows as soon as there is
    // something to send.
    let enter_sends = store.read(cx).layout.enter_key.sends(false, false);
    let show_multiline_hint = if enter_sends {
        total_rows > 1 || current_text.contains("```")
    } else {
        !current_text.trim().is_empty()
    };
    let show_floating_hint = autocomplete_bar.is_none()
        && (!typing_line.is_empty() || show_multiline_hint);

    div()
        .id("composer-container")
        .relative()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .px_4()
        .pb_2()
        .pt_1()
        .flex()
        .flex_col()
        .on_drop(move |paths: &ExternalPaths, _, cx| stage_dropped(&store_drop, paths, cx))
        .when(show_floating_hint, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(-18.0))
                    .left(px(20.0))
                    .right(px(20.0))
                    .h(px(18.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div().when(!typing_line.is_empty(), |chip| {
                            chip.px_2()
                                .py_0p5()
                                .rounded(p.scaled_radius(rems(0.25)))
                                .bg(p.chat.opacity(0.92))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .truncate()
                                .child(typing_line.clone())
                        }),
                    )
                    .when(show_multiline_hint, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded(p.scaled_radius(rems(0.25)))
                                .bg(p.chat.opacity(0.92))
                                .text_size(px(10.5))
                                .text_color(p.faint)
                                .child(if enter_sends {
                                    "Shift+Enter for newline"
                                } else if cfg!(target_os = "macos") {
                                    "⌘+Enter to send"
                                } else {
                                    "Ctrl+Enter to send"
                                }),
                        )
                    }),
            )
        })
        .children(autocomplete_bar)
        .child(
            div()
                .id("composer-card")
                .w_full()
                .min_w_0()
                .rounded(outer_r)
                .overflow_hidden()
                .bg(p.sunken)
                .border_1()
                .border_color(if is_focused { ring_color } else { p.line })
                .flex()
                .flex_col()
                .children(reply_banner)
                .children(staged_shelf)
                .children(caption_editor.render(store, &room.id, &staged, &p, cx))
                .child(
                    div()
                        .id("composer-pill")
                        .w_full()
                        .min_w_0()
                        .min_h(px(52.0))
                        .px_2p5()
                        .py(px(10.0))
                        .flex()
                        .items_start()
                        .gap_1p5()
                        .child(
                            div()
                                .h(px(32.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(
                                    Popover::new("composer-plus-pop")
                                        .open(composer_plus_open)
                                        .side(Side::Top)
                                        .align(Align::Start)
                                        .width(px(if code_snippet_open { 290.0 } else { 248.0 }))
                                        .on_open_change(move |open, _, cx| {
                                            store_plus_toggle.update(cx, |s, cx| {
                                                s.composer_plus_open = open;
                                                if !open {
                                                    s.code_snippet_open = false;
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .trigger(attach_tooltip(
                                            div().id("wrap-composer-plus").child(
                                                Button::new("composer-plus-btn", "")
                                                    .size(ButtonSize::Sm)
                                                    .variant(if composer_plus_open {
                                                        ButtonVariant::Secondary
                                                    } else {
                                                        ButtonVariant::Ghost
                                                    })
                                                    .icon(if composer_plus_open {
                                                        Lucide::X
                                                    } else {
                                                        Lucide::Plus
                                                    })
                                                    .w(px(32.0))
                                                    .h(px(32.0))
                                                    .p_0()
                                                    .rounded(inner_r),
                                            ),
                                            "tip-composer-plus",
                                            "More Actions",
                                        ))
                                        .content(plus_pop_content),
                                ),
                        )
                        .child(
                            div()
                                .id("composer-text-wrap")
                                .key_context("HushroomChatComposer")
                                .role(Role::TextInput)
                                .flex_1()
                                .min_w_0()
                                .min_h(px(32.0))
                                .max_h(px(152.0))
                                .py(px(6.0))
                                .px_1()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .cursor(CursorStyle::IBeam)
                                .flex()
                                .flex_col()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    let fh = ci_focus.read(cx).focus_handle.clone();
                                    if !fh.is_focused(window) {
                                        window.focus(&fh, cx);
                                    }
                                })
                                .on_action(move |_: &ComposerSubmit, window, cx| {
                                    if ac_count > 0 {
                                        st_submit.update(cx, |s, cx| {
                                            accept_active_autocomplete(s, cx);
                                        });
                                    } else if st_submit.read(cx).layout.enter_key.sends(false, false) {
                                        st_submit.update(cx, |s, cx| {
                                            s.send_current_message(cx);
                                        });
                                    } else {
                                        let next_text = ci_enter.update(cx, |inp, cx| {
                                            inp.replace_text_in_range(None, "\n", window, cx);
                                            inp.content.to_string()
                                        });
                                        st_submit.update(cx, |s, cx| {
                                            s.dispatch(Action::SetDraft(next_text), cx);
                                        });
                                    }
                                })
                                .on_action(move |_: &ComposerSend, _, cx| {
                                    if st_send.read(cx).layout.enter_key.sends(false, true) {
                                        st_send.update(cx, |s, cx| {
                                            s.send_current_message(cx);
                                        });
                                    }
                                })
                                .on_action(move |_: &ComposerNewline, window, cx| {
                                    let next_text = ci_newline.update(cx, |inp, cx| {
                                        inp.replace_text_in_range(None, "\n", window, cx);
                                        inp.content.to_string()
                                    });
                                    st_newline.update(cx, |s, cx| {
                                        s.dispatch(Action::SetDraft(next_text), cx);
                                    });
                                })
                                .on_action(move |_: &ComposerUp, _, cx| {
                                    if ac_count > 0 {
                                        st_up.update(cx, |s, cx| {
                                            s.autocomplete_idx = s
                                                .autocomplete_idx
                                                .checked_sub(1)
                                                .unwrap_or(ac_count - 1);
                                            cx.notify();
                                        });
                                    } else if ci_up.read(cx).content.is_empty() && mq_up.is_none()
                                    {
                                        st_up.update(cx, |s, cx| {
                                            s.dispatch(Action::EditLast, cx);
                                        });
                                    } else {
                                        cx.propagate();
                                    }
                                })
                                .on_action(move |_: &ComposerDown, _, cx| {
                                    if ac_count > 0 {
                                        st_down.update(cx, |s, cx| {
                                            s.autocomplete_idx = (s.autocomplete_idx + 1) % ac_count;
                                            cx.notify();
                                        });
                                    } else {
                                        cx.propagate();
                                    }
                                })
                                .on_action(move |_: &ComposerTab, _, cx| {
                                    if ac_count > 0 {
                                        st_tab.update(cx, |s, cx| {
                                            accept_active_autocomplete(s, cx);
                                        });
                                    } else {
                                        cx.propagate();
                                    }
                                })
                                .on_action(move |_: &ComposerPaste, _, cx| {
                                    let handled = st_paste
                                        .update(cx, |s, cx| s.paste_smart_from_clipboard(cx));
                                    if !handled {
                                        cx.propagate();
                                    }
                                })
                                .on_action(move |_: &ComposerEscape, _, cx| {
                                    if ac_count > 0 {
                                        st_esc.update(cx, |s, cx| {
                                            s.dispatch(Action::MentionQuery(None), cx);
                                        });
                                    } else if has_reply {
                                        st_esc.update(cx, |s, cx| {
                                            s.dispatch(Action::CancelCompose, cx);
                                        });
                                    } else {
                                        cx.propagate();
                                    }
                                })
                                .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
                                    let k = &ev.keystroke;
                                    if k.key == "enter" && k.modifiers.shift {
                                        let next_text = ci_fallback_keys.update(cx, |inp, cx| {
                                            inp.replace_text_in_range(None, "\n", window, cx);
                                            inp.content.to_string()
                                        });
                                        st_fallback_keys.update(cx, |s, cx| {
                                            s.dispatch(Action::SetDraft(next_text), cx);
                                        });
                                        cx.stop_propagation();
                                    } else if (k.modifiers.control || k.modifiers.platform)
                                        && !k.modifiers.alt
                                        && !k.modifiers.shift
                                    {
                                        if k.key.eq_ignore_ascii_case("e") {
                                            st_fallback_keys.update(cx, |s, cx| {
                                                if s.emoji_picker.is_some()
                                                    && s.expression_tab == ExpressionTab::Emoji
                                                {
                                                    s.emoji_picker = None;
                                                } else {
                                                    s.expression_tab = ExpressionTab::Emoji;
                                                    s.emoji_picker = Some(EmojiTarget::Composer);
                                                }
                                                cx.notify();
                                            });
                                            cx.stop_propagation();
                                        } else if k.key.eq_ignore_ascii_case("g") {
                                            st_fallback_keys.update(cx, |s, cx| {
                                                if s.emoji_picker.is_some()
                                                    && s.expression_tab == ExpressionTab::Gifs
                                                {
                                                    s.emoji_picker = None;
                                                } else {
                                                    s.expression_tab = ExpressionTab::Gifs;
                                                    s.emoji_picker = Some(EmojiTarget::Composer);
                                                }
                                                cx.notify();
                                            });
                                            cx.stop_propagation();
                                        }
                                    }
                                })
                                .child(input_canvas),
                        )
                        .child(
                            div()
                                .h(px(32.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Popover::new("composer-emoji-pop")
                                        .open(emoji_open)
                                        .side(Side::Top)
                                        .align(Align::End)
                                        .width(px(396.0))
                                        .on_open_change(move |open, _, cx| {
                                            store_emoji_toggle.update(cx, |s, cx| {
                                                if !open {
                                                    s.emoji_picker = None;
                                                } else if s.emoji_picker.is_none() {
                                                    s.emoji_picker = Some(EmojiTarget::Composer);
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .trigger(
                                            div()
                                                .h(px(32.0))
                                                .flex()
                                                .items_center()
                                                .gap_0p5()
                                                .child(attach_tooltip(
                                                    div()
                                                        .id("wrap-composer-gif")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            move |_, window, cx| {
                                                                window.prevent_default();
                                                                cx.stop_propagation();
                                                                store_gif_toggle.update(
                                                                    cx,
                                                                    |s, cx| {
                                                                        if s.emoji_picker.is_some()
                                                                            && s.expression_tab
                                                                                == ExpressionTab::Gifs
                                                                        {
                                                                            s.emoji_picker = None;
                                                                        } else {
                                                                            s.expression_tab =
                                                                                ExpressionTab::Gifs;
                                                                            s.emoji_picker = Some(
                                                                                EmojiTarget::Composer,
                                                                            );
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                );
                                                            },
                                                        )
                                                        .child(
                                                            Button::new("composer-gif-btn", "GIF")
                                                                .size(ButtonSize::Xs)
                                                                .variant(
                                                                    if emoji_open
                                                                        && expression_tab
                                                                            == ExpressionTab::Gifs
                                                                    {
                                                                        ButtonVariant::Secondary
                                                                    } else {
                                                                        ButtonVariant::Ghost
                                                                    },
                                                                )
                                                                .h(px(32.0))
                                                                .rounded(inner_r),
                                                        ),
                                                    "tip-composer-gif",
                                                    "GIFs (Ctrl+G)",
                                                ))
                                                .child(attach_tooltip(
                                                    div()
                                                        .id("wrap-composer-sticker")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            move |_, window, cx| {
                                                                window.prevent_default();
                                                                cx.stop_propagation();
                                                                store_sticker_toggle.update(
                                                                    cx,
                                                                    |s, cx| {
                                                                        if s.emoji_picker.is_some()
                                                                            && s.expression_tab
                                                                                == ExpressionTab::Stickers
                                                                        {
                                                                            s.emoji_picker = None;
                                                                        } else {
                                                                            s.expression_tab =
                                                                                ExpressionTab::Stickers;
                                                                            s.emoji_picker = Some(
                                                                                EmojiTarget::Composer,
                                                                            );
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                );
                                                            },
                                                        )
                                                        .child(
                                                            Button::new(
                                                                "composer-sticker-btn",
                                                                "",
                                                            )
                                                            .size(ButtonSize::Sm)
                                                            .variant(
                                                                if emoji_open
                                                                    && expression_tab
                                                                        == ExpressionTab::Stickers
                                                                {
                                                                    ButtonVariant::Secondary
                                                                } else {
                                                                    ButtonVariant::Ghost
                                                                },
                                                            )
                                                            .icon(Lucide::Sparkles)
                                                            .w(px(32.0))
                                                            .h(px(32.0))
                                                            .p_0()
                                                            .rounded(inner_r),
                                                        ),
                                                    "tip-composer-sticker",
                                                    "Stickers",
                                                ))
                                                .child(attach_tooltip(
                                                    div()
                                                        .id("wrap-composer-emoji")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            move |_, window, cx| {
                                                                window.prevent_default();
                                                                cx.stop_propagation();
                                                                store_emoji_btn.update(
                                                                    cx,
                                                                    |s, cx| {
                                                                        if s.emoji_picker.is_some()
                                                                            && s.expression_tab
                                                                                == ExpressionTab::Emoji
                                                                        {
                                                                            s.emoji_picker = None;
                                                                        } else {
                                                                            s.expression_tab =
                                                                                ExpressionTab::Emoji;
                                                                            s.emoji_picker = Some(
                                                                                EmojiTarget::Composer,
                                                                            );
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                );
                                                            },
                                                        )
                                                        .child(
                                                            Button::new("composer-emoji-btn", "")
                                                                .size(ButtonSize::Sm)
                                                                .variant(
                                                                    if emoji_open
                                                                        && expression_tab
                                                                            == ExpressionTab::Emoji
                                                                    {
                                                                        ButtonVariant::Secondary
                                                                    } else {
                                                                        ButtonVariant::Ghost
                                                                    },
                                                                )
                                                                .icon(Lucide::Smile)
                                                                .w(px(32.0))
                                                                .h(px(32.0))
                                                                .p_0()
                                                                .rounded(inner_r),
                                                        ),
                                                    "tip-composer-emoji",
                                                    "Emoji (Ctrl+E)",
                                                )),
                                        )
                                        .content(emoji_pop_content),
                                )
                                .child(attach_tooltip(
                                    div().id("wrap-composer-send").child(
                                        Button::new("composer-send-btn", "")
                                            .size(ButtonSize::Sm)
                                            .variant(if can_send {
                                                ButtonVariant::Default
                                            } else {
                                                ButtonVariant::Ghost
                                            })
                                            .icon(Lucide::Send)
                                            .w(px(32.0))
                                            .h(px(32.0))
                                            .p_0()
                                            .rounded(inner_r)
                                            .disabled(!can_send)
                                            .on_click(move |_, _, cx| {
                                                store_send
                                                    .update(cx, |s, cx| s.send_current_message(cx));
                                            }),
                                    ),
                                    "tip-composer-send",
                                    "Send Message (Enter)",
                                )),
                        ),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn build_expression_picker_popover(
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    emoji_picker: Option<EmojiTarget>,
    expression_tab: ExpressionTab,
    gif_shrink_inline: bool,
    add_custom_emoji_open: bool,
    emoji_cat_idx: usize,
    emoji_cat_state: &Entity<usize>,
    emoji_list: &Arc<Vec<EmojiEntry>>,
    emoji_search_input: &Entity<kit::text::InputState>,
    custom_emoji_shortcode_input: &Entity<kit::text::InputState>,
    custom_emoji_url_input: &Entity<kit::text::InputState>,
    emoji_scroll: &Entity<kit::scroll::SmoothScrollState>,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = p.clone();
    let emoji_query = emoji_search_input
        .read(cx)
        .content
        .trim()
        .trim_matches(':')
        .to_ascii_lowercase();
    // The GIFs tab searches gifs.nostr.build for a message; a reaction
    // picks from the account's own GIFs only.
    let composing = !matches!(emoji_picker, Some(EmojiTarget::Reaction(_)));
    if composing && expression_tab == ExpressionTab::Gifs {
        let raw = emoji_search_input.read(cx).content.to_string();
        if crate::gif_search::effective_query(&raw) != store.read(cx).gif_search.wanted {
            let st = store.clone();
            cx.defer(move |app| {
                st.update(app, |s, cx| s.want_gif_search(&raw, cx));
            });
        }
    }

    // Collect custom emojis, stickers, and user GIFs from CordnSnapshot
    let (custom_emojis, sticker_items, user_gifs, frequent_list, selected_room_id) = {
        let s = store.read(cx);
        let mut custom = Vec::new();
        let mut stickers = Vec::new();
        let mut gifs = Vec::new();
        if let Some(ref snap) = s.app.state.cordn {
            for pack in &snap.emoji_packs {
                let is_sticker = pack.is_sticker_pack();
                // Only the open tab's pictures are asked for.
                let shown = if is_sticker {
                    expression_tab == ExpressionTab::Stickers
                } else {
                    expression_tab == ExpressionTab::Emoji
                };
                for em in &pack.emoji {
                    let pic = snap.custom_emoji_pictures.get(&em.name);
                    if pic.is_none() && shown {
                        s.images.want_expression(&em.name);
                    }
                    let ri = pic.and_then(|pic| s.images.get_picture(pic));
                    if is_sticker {
                        stickers.push((em.name.clone(), ri));
                    } else {
                        custom.push((em.name.clone(), ri));
                    }
                }
            }
            for g in &snap.user_gifs {
                let pic = snap.custom_emoji_pictures.get(&g.shortcode);
                if pic.is_none() && expression_tab == ExpressionTab::Gifs {
                    s.images.want_expression(&g.shortcode);
                }
                let ri = pic.and_then(|pic| s.images.get_picture(pic));
                gifs.push((g.shortcode.clone(), g.title.clone(), g.url.clone(), ri));
            }
        }
        (
            custom,
            stickers,
            gifs,
            s.frequent_custom_emojis.clone(),
            s.app.state.selected.clone(),
        )
    };

    // Top 3-tab switcher: [😀 Emoji | ✨ Stickers | 🎬 GIFs]
    let mode_tabs: &[(ExpressionTab, &str, Lucide)] = &[
        (ExpressionTab::Emoji, "Emoji", Lucide::Smile),
        (ExpressionTab::Stickers, "Stickers", Lucide::Sparkles),
        (ExpressionTab::Gifs, "GIFs", Lucide::Image),
    ];
    let mode_bar = div()
        .w_full()
        .p_1()
        .rounded(p.scaled_radius(rems(0.5)))
        .bg(p.sunken)
        .border_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .gap_1()
        .children(mode_tabs.iter().map(|&(tab, label, ic)| {
            let active = expression_tab == tab;
            let st_tab = store.clone();
            let sc_reset = emoji_scroll.clone();
            div()
                .id(SharedString::from(format!("expr-mode-{label}")))
                .flex_1()
                .py_1()
                .px_2()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(if active {
                    p.panel
                } else {
                    gpui::transparent_black()
                })
                .hover(move |st| if active { st } else { st.bg(p.hover) })
                .flex()
                .items_center()
                .justify_center()
                .gap_1p5()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    sc_reset.update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                    st_tab.update(cx, |s, cx| {
                        s.expression_tab = tab;
                        cx.notify();
                    });
                })
                .child(
                    Icon::new(ic)
                        .size(px(13.5))
                        .color(if active { p.accent } else { p.muted }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { p.text } else { p.muted })
                        .child(label),
                )
        }));

    let st_add_toggle = store.clone();
    let search_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap_1p5()
        .child(
            div().flex_1().min_w_0().child(
                Input::new("emoji-search-input")
                    .state(emoji_search_input)
                    .placeholder(match expression_tab {
                        ExpressionTab::Emoji => "Search :shortcode: or emoji...",
                        ExpressionTab::Stickers => "Search stickers...",
                        ExpressionTab::Gifs if composing => "Search GIFs...",
                        ExpressionTab::Gifs => "Search your GIFs...",
                    }),
            ),
        )
        .child(
            Button::new(
                "expr-toggle-add-custom",
                if add_custom_emoji_open {
                    "Close"
                } else {
                    "+ Add"
                },
            )
            .size(ButtonSize::Sm)
            .variant(if add_custom_emoji_open {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Outline
            })
            .on_click(move |_, _, cx| {
                st_add_toggle.update(cx, |s, cx| {
                    s.add_custom_emoji_open = !s.add_custom_emoji_open;
                    cx.notify();
                });
            }),
        );

    let st_save_custom = store.clone();
    let sc_inp_save = custom_emoji_shortcode_input.clone();
    let url_inp_save = custom_emoji_url_input.clone();
    let st_upload_custom = store.clone();
    let is_gif_tab = expression_tab == ExpressionTab::Gifs;
    let add_custom_drawer: Option<gpui::AnyElement> = add_custom_emoji_open.then(|| {
        div()
            .w_full()
            .p_2()
            .rounded(p.scaled_radius(rems(0.5)))
            .bg(p.sunken)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(if is_gif_tab {
                        "Add Custom GIF (:shortcode: + URL or Local File)"
                    } else {
                        "Add Custom Emoji (:shortcode: + Image/GIF URL)"
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div().w(px(130.0)).child(
                            Input::new("custom-emoji-sc-inp")
                                .state(custom_emoji_shortcode_input)
                                .placeholder(":shortcode:"),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new("custom-emoji-url-inp")
                                .state(custom_emoji_url_input)
                                .placeholder("https://.../image.gif"),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        Button::new("custom-emoji-upload-file-btn", "Upload Local GIF/Image")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Outline)
                            .on_click(move |_, _, cx| {
                                pick_files_async(
                                    "Select Custom Emoji or GIF",
                                    &st_upload_custom,
                                    cx,
                                    |paths, s, cx| {
                                        let shrink = s.expression_tab != ExpressionTab::Gifs
                                            || s.gif_shrink_inline;
                                        s.dispatch(Action::Stage(paths), cx);
                                        if shrink
                                            && let Some(room) = s.app.state.selected.clone()
                                            && let Some(last_idx) =
                                                s.app.state.staged().len().checked_sub(1)
                                        {
                                            let _ = room;
                                            s.dispatch(Action::ToggleShrinkInline(last_idx), cx);
                                        }
                                        s.emoji_picker = None;
                                    },
                                );
                            }),
                    )
                    .child(
                        Button::new("custom-emoji-save-btn", "Save to Picker")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Default)
                            .on_click(move |_, _, cx| {
                                let sc = sc_inp_save.read(cx).content.trim().to_owned();
                                let url = url_inp_save.read(cx).content.trim().to_owned();
                                if url.is_empty() {
                                    toast_error(
                                        "Enter an image or GIF URL",
                                        Some("Or click Upload Local GIF/Image"),
                                        cx,
                                    );
                                    return;
                                }
                                let sc_final = if sc.is_empty() {
                                    url.rsplit('/')
                                        .next()
                                        .unwrap_or("custom")
                                        .to_owned()
                                } else {
                                    sc
                                };
                                sc_inp_save.update(cx, |inp, cx| inp.set_content("", cx));
                                url_inp_save.update(cx, |inp, cx| inp.set_content("", cx));
                                st_save_custom.update(cx, |s, cx| {
                                    s.add_custom_emoji_open = false;
                                    if is_gif_tab || url.to_ascii_lowercase().contains(".gif") {
                                        s.cordn_cmd(
                                            chat::CordnCommand::AddUserGif {
                                                shortcode: sc_final.clone(),
                                                title: sc_final.clone(),
                                                url,
                                            },
                                            cx,
                                        );
                                    } else {
                                        s.cordn_cmd(
                                            chat::CordnCommand::AddCustomEmoji {
                                                shortcode: sc_final.clone(),
                                                url,
                                            },
                                            cx,
                                        );
                                    }
                                    s.record_custom_emoji_use(&sc_final);
                                    toast_success(
                                        "Saved custom expression",
                                        Some(format!(":{sc_final}: is ready to use")),
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
            .into_any_element()
    });

    // Build body based on active `expression_tab`
    let body_el: gpui::AnyElement = match expression_tab {
        ExpressionTab::Emoji => {
            // Compact 9-icon category bar so all categories after Travel fit on one row!
            let cat_bar = div()
                .w_full()
                .px_1()
                .py_0p5()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(p.sunken)
                .flex()
                .items_center()
                .justify_between()
                .children(
                    EMOJI_CATEGORY_TABS
                        .iter()
                        .enumerate()
                        .map(|(cix, &(icon_glyph, title))| {
                            let active = cix == emoji_cat_idx;
                            let cat_set = emoji_cat_state.clone();
                            let sc_reset = emoji_scroll.clone();
                            attach_tooltip(
                                div()
                                    .id(SharedString::from(format!("ecat-btn-{cix}")))
                                    .w(px(36.0))
                                    .h(px(28.0))
                                    .rounded(p.scaled_radius(rems(0.375)))
                                    .bg(if active {
                                        p.active
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .hover(move |st| st.bg(p.hover))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        cat_set.update(cx, |v, _| *v = cix);
                                        sc_reset.update(cx, |sc, _| sc.set_scroll_y_synced(0.0));
                                    })
                                    .child(icon_glyph),
                                SharedString::from(format!("ecat-tip-{cix}")),
                                title,
                            )
                        }),
                );

            // Custom + Frequent emojis (shown when `emoji_cat_idx == 0` or when searching)
            let mut all_custom_pool: Vec<(String, Option<Arc<RenderImage>>)> = custom_emojis.clone();
            for (sc, ri) in &sticker_items {
                if !all_custom_pool.iter().any(|(k, _)| k == sc) {
                    all_custom_pool.push((sc.clone(), ri.clone()));
                }
            }
            for (sc, _, _, ri) in &user_gifs {
                if !all_custom_pool.iter().any(|(k, _)| k == sc) {
                    all_custom_pool.push((sc.clone(), ri.clone()));
                }
            }
            // Sort by frequent_list first
            all_custom_pool.sort_by_key(|(sc, _)| {
                frequent_list
                    .iter()
                    .position(|f| f.eq_ignore_ascii_case(sc))
                    .unwrap_or(999)
            });

            let matching_custom: Vec<(String, Option<Arc<RenderImage>>)> = all_custom_pool
                .into_iter()
                .filter(|(sc, _)| {
                    emoji_query.is_empty() || sc.to_ascii_lowercase().contains(&emoji_query)
                })
                .collect();

            let visible_unicode: Vec<EmojiEntry> = if !emoji_query.is_empty() {
                emoji_catalog::search_shortcodes(emoji_list, &emoji_query, 128)
                    .into_iter()
                    .cloned()
                    .collect()
            } else if emoji_cat_idx == 0 {
                emoji_list.iter().take(48).cloned().collect()
            } else {
                let active_cat = EMOJI_CATEGORY_TABS
                    .get(emoji_cat_idx)
                    .map(|&(_, name)| name)
                    .unwrap_or("Smileys & People");
                emoji_list
                    .iter()
                    .filter(|e| e.category == active_cat)
                    .cloned()
                    .collect()
            };

            let show_custom_section =
                (emoji_cat_idx == 0 || !emoji_query.is_empty()) && !matching_custom.is_empty();

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .when(emoji_query.is_empty(), |d| d.child(cat_bar))
                .child(
                    div().w_full().h(px(230.0)).flex().flex_col().child(
                        SmoothScrollViewport::new("emoji-picker-scroll-vp", emoji_scroll).child(
                            div()
                                .w_full()
                                .pr_2()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .when(show_custom_section, |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p.muted)
                                                    .child("CUSTOM EMOJIS & FREQUENT (:SHORTCODES:)"),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(
                                                        matching_custom.into_iter().enumerate().map(
                                                            |(cix, (sc, ri_opt))| {
                                                                let st_pick = store.clone();
                                                                let target = emoji_picker.clone();
                                                                let sc_click = sc.clone();
                                                                let label = format!(":{sc}:");
                                                                attach_tooltip(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "cust-em-tile-{cix}"
                                                                            ),
                                                                        ))
                                                                        .w(px(34.0))
                                                                        .h(px(34.0))
                                                                        .rounded(p.scaled_radius(rems(0.375)))
                                                                        .bg(p.sunken)
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .hover(move |s| {
                                                                            s.bg(p.hover)
                                                                        })
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            move |_, window, cx| {
                                                                                window
                                                                                    .prevent_default();
                                                                                cx.stop_propagation();
                                                                                st_pick.update(
                                                                                    cx,
                                                                                    |s, cx| {
                                                                                        s.record_custom_emoji_use(&sc_click);
                                                                                        let token = format!(":{sc_click}:");
                                                                                        match target.clone().unwrap_or(EmojiTarget::Composer) {
                                                                                            EmojiTarget::Composer => {
                                                                                                s.insert_composer_snippet(&format!("{token} "), 0, cx);
                                                                                            }
                                                                                            EmojiTarget::Reaction(item) => {
                                                                                                s.dispatch(
                                                                                                    Action::React {
                                                                                                        item,
                                                                                                        key: token,
                                                                                                    },
                                                                                                    cx,
                                                                                                );
                                                                                            }
                                                                                        }
                                                                                        s.emoji_picker = None;
                                                                                    },
                                                                                );
                                                                            },
                                                                        )
                                                                        .child(match ri_opt {
                                                                            Some(ri) => img(ri)
                                                                                .w(px(26.0))
                                                                                .h(px(26.0))
                                                                                .object_fit(gpui::ObjectFit::Contain)
                                                                                .into_any_element(),
                                                                            None => div()
                                                                                .text_size(px(10.0))
                                                                                .text_color(p.accent)
                                                                                .truncate()
                                                                                .child(sc)
                                                                                .into_any_element(),
                                                                        }),
                                                                    SharedString::from(format!(
                                                                        "cust-em-tip-{cix}"
                                                                    )),
                                                                    label,
                                                                )
                                                            },
                                                        ),
                                                    ),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(p.muted)
                                                .child(
                                                    EMOJI_CATEGORY_TABS
                                                        .get(emoji_cat_idx)
                                                        .map(|&(_, t)| t)
                                                        .unwrap_or("Emojis"),
                                                ),
                                        )
                                        .child(
                                            div().w_full().flex().flex_wrap().gap_1().children(
                                                visible_unicode.into_iter().enumerate().map(
                                                    |(eix, entry)| {
                                                        let st_pick = store.clone();
                                                        let target = emoji_picker.clone();
                                                        let glyph = entry.glyph.to_owned();
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "emoji-tile-{eix}"
                                                            )))
                                                            .w(px(32.0))
                                                            .h(px(32.0))
                                                            .rounded(p.scaled_radius(rems(0.375)))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_base()
                                                            .hover(move |s| s.bg(p.hover))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                move |_, window, cx| {
                                                                    window.prevent_default();
                                                                    cx.stop_propagation();
                                                                    st_pick.update(cx, |s, cx| {
                                                                        match target
                                                                            .clone()
                                                                            .unwrap_or(
                                                                                EmojiTarget::Composer,
                                                                            )
                                                                        {
                                                                            EmojiTarget::Composer => {
                                                                                s.insert_composer_snippet(
                                                                                    &glyph,
                                                                                    0,
                                                                                    cx,
                                                                                );
                                                                            }
                                                                            EmojiTarget::Reaction(
                                                                                item,
                                                                            ) => {
                                                                                s.dispatch(
                                                                                    Action::React {
                                                                                        item,
                                                                                        key: glyph
                                                                                            .clone(),
                                                                                    },
                                                                                    cx,
                                                                                );
                                                                            }
                                                                        }
                                                                        s.emoji_picker = None;
                                                                    });
                                                                },
                                                            )
                                                            .child(entry.glyph)
                                                    },
                                                ),
                                            ),
                                        ),
                                ),
                        ),
                    ),
                )
                .into_any_element()
        }
        ExpressionTab::Stickers => {
            let filtered_stickers: Vec<(String, Option<Arc<RenderImage>>)> = sticker_items
                .into_iter()
                .filter(|(sc, _)| {
                    emoji_query.is_empty() || sc.to_ascii_lowercase().contains(&emoji_query)
                })
                .collect();

            div()
                .w_full()
                .h(px(260.0))
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("emoji-picker-scroll-vp", emoji_scroll).child(
                        div()
                            .w_full()
                            .pr_2()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(filtered_stickers.into_iter().enumerate().map(
                                |(six, (sc, ri_opt))| {
                                    let st_pick = store.clone();
                                    let target = emoji_picker.clone();
                                    let sc_click = sc.clone();
                                    div()
                                        .id(SharedString::from(format!("sticker-tile-{six}")))
                                        .w(px(82.0))
                                        .p_1p5()
                                        .rounded(p.scaled_radius(rems(0.5)))
                                        .bg(p.sunken)
                                        .border_1()
                                        .border_color(p.line)
                                        .hover(move |st| st.bg(p.hover).border_color(p.accent))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap_1()
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            st_pick.update(cx, |s, cx| {
                                                s.record_custom_emoji_use(&sc_click);
                                                let token = format!(":{sc_click}:");
                                                match target
                                                    .clone()
                                                    .unwrap_or(EmojiTarget::Composer)
                                                {
                                                    EmojiTarget::Composer => {
                                                        if s.composer_input
                                                            .read(cx)
                                                            .content
                                                            .trim()
                                                            .is_empty()
                                                        {
                                                            s.insert_composer_snippet(&token, 0, cx);
                                                            s.send_current_message(cx);
                                                        } else {
                                                            s.insert_composer_snippet(
                                                                &format!("{token} "),
                                                                0,
                                                                cx,
                                                            );
                                                        }
                                                    }
                                                    EmojiTarget::Reaction(item) => {
                                                        s.dispatch(
                                                            Action::React { item, key: token },
                                                            cx,
                                                        );
                                                    }
                                                }
                                                s.emoji_picker = None;
                                            });
                                        })
                                        .child(match ri_opt {
                                            Some(ri) => img(ri)
                                                .w(px(56.0))
                                                .h(px(56.0))
                                                .object_fit(gpui::ObjectFit::Contain)
                                                .into_any_element(),
                                            None => Icon::new(Lucide::Sparkles)
                                                .size(px(28.0))
                                                .color(p.accent)
                                                .into_any_element(),
                                        })
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_center()
                                                .text_size(px(10.0))
                                                .text_color(p.muted)
                                                .child(format!(":{sc}:")),
                                        )
                                },
                            )),
                    ),
                )
                .into_any_element()
        }
        ExpressionTab::Gifs => {
            let st_toggle_shrink = store.clone();
            let st_upload_gif = store.clone();
            let filtered_gifs: Vec<(String, String, String, Option<Arc<RenderImage>>)> = user_gifs
                .into_iter()
                .filter(|(sc, title, _, _)| {
                    emoji_query.is_empty()
                        || sc.to_ascii_lowercase().contains(&emoji_query)
                        || title.to_ascii_lowercase().contains(&emoji_query)
                })
                .collect();

            let size_toggle_bar = div()
                .w_full()
                .p_1p5()
                .rounded(p.scaled_radius(rems(0.5)))
                .bg(p.sunken)
                .border_1()
                .border_color(if gif_shrink_inline { p.accent } else { p.line })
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
                            Icon::new(if gif_shrink_inline {
                                Lucide::Minimize2
                            } else {
                                Lucide::Maximize2
                            })
                            .size(px(13.5))
                            .color(if gif_shrink_inline {
                                p.accent
                            } else {
                                p.secondary
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(if gif_shrink_inline {
                                    "Mode: Shrink Inline (:emoji:)"
                                } else {
                                    "Mode: Full Size GIF"
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new(
                                "gif-picker-shrink-toggle",
                                if gif_shrink_inline {
                                    "Switch to Full Size"
                                } else {
                                    "Shrink Inline"
                                },
                            )
                            .size(ButtonSize::Xs)
                            .variant(if gif_shrink_inline {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Outline
                            })
                            .on_click(move |_, _, cx| {
                                st_toggle_shrink.update(cx, |s, cx| {
                                    s.gif_shrink_inline = !s.gif_shrink_inline;
                                    cx.notify();
                                });
                            }),
                        )
                        .child(
                            Button::new("gif-picker-stage-file", "Stage File")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .on_click(move |_, _, cx| {
                                    pick_files_async(
                                        "Select GIF File",
                                        &st_upload_gif,
                                        cx,
                                        |paths, s, cx| {
                                            let shrink = s.gif_shrink_inline;
                                            s.dispatch(Action::Stage(paths), cx);
                                            if shrink
                                                && let Some(last_idx) =
                                                    s.app.state.staged().len().checked_sub(1)
                                            {
                                                s.dispatch(
                                                    Action::ToggleShrinkInline(last_idx),
                                                    cx,
                                                );
                                            }
                                            s.emoji_picker = None;
                                        },
                                    );
                                }),
                        ),
                );

            let nostr_section = composing.then(|| {
                nostr_build_gifs(store, emoji_search_input, &p, !filtered_gifs.is_empty(), cx)
            });
            let gif_credit = composing.then(|| gif_credit(&p));

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(size_toggle_bar)
                .child(
                    div().w_full().h(px(225.0)).flex().flex_col().child(
                        SmoothScrollViewport::new("emoji-picker-scroll-vp", emoji_scroll).child(
                            div().w_full().flex().flex_col().gap_2().children(
                                (composing && !filtered_gifs.is_empty())
                                    .then(|| gif_section_label("Your GIFs", &p)),
                            ).child(
                            if filtered_gifs.is_empty() && composing {
                                div().into_any_element()
                            } else if filtered_gifs.is_empty() {
                                div()
                                    .w_full()
                                    .h(px(190.0))
                                    .p_4()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .text_center()
                                    .child(Icon::new(Lucide::Image).size(px(26.0)).color(p.muted))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("No preloaded GIFs yet"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(p.muted)
                                            .child(
                                                "Click '+ Add' or 'Stage File' above to add GIFs, or toggle 'Shrink Inline' to send small inline reaction GIFs.",
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .pr_2()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .children(filtered_gifs.into_iter().enumerate().map(
                                        |(gix, (sc, _title, url, ri_opt))| {
                                            let st_pick = store.clone();
                                            let target = emoji_picker.clone();
                                            let sc_click = sc.clone();
                                            let url_click = url.clone();
                                            let room_click = selected_room_id.clone();
                                            div()
                                                .id(SharedString::from(format!("gif-tile-{gix}")))
                                                .w(px(114.0))
                                                .p_1p5()
                                                .rounded(p.scaled_radius(rems(0.5)))
                                                .bg(p.sunken)
                                                .border_1()
                                                .border_color(p.line)
                                                .hover(move |st| {
                                                    st.bg(p.hover).border_color(p.accent)
                                                })
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap_1()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |_, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                        st_pick.update(cx, |s, cx| {
                                                            s.record_custom_emoji_use(&sc_click);
                                                            let token = format!(":{sc_click}:");
                                                            match target
                                                                .clone()
                                                                .unwrap_or(EmojiTarget::Composer)
                                                            {
                                                                EmojiTarget::Composer => {
                                                                    if s.gif_shrink_inline {
                                                                        // Insert `:shortcode:` inline in the composer so it renders shrunk inline with text!
                                                                        s.insert_composer_snippet(
                                                                            &format!("{token} "),
                                                                            0,
                                                                            cx,
                                                                        );
                                                                    } else if let Some(ref rid) =
                                                                        room_click
                                                                    {
                                                                        s.cordn_cmd(
                                                                            chat::CordnCommand::SendInlineGif {
                                                                                room: rid.clone(),
                                                                                shortcode: sc_click.clone(),
                                                                                url: url_click.clone(),
                                                                                shrink_inline: false,
                                                                            },
                                                                            cx,
                                                                        );
                                                                    }
                                                                }
                                                                EmojiTarget::Reaction(item) => {
                                                                    s.dispatch(
                                                                        Action::React {
                                                                            item,
                                                                            key: token,
                                                                        },
                                                                        cx,
                                                                    );
                                                                }
                                                            }
                                                            s.emoji_picker = None;
                                                        });
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(74.0))
                                                        .rounded(p.scaled_radius(rems(0.375)))
                                                        .bg(p.panel)
                                                        .overflow_hidden()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(match ri_opt {
                                                            Some(ri) => img(ri)
                                                                .when(gif_shrink_inline, |i| {
                                                                    i.w(px(32.0))
                                                                        .h(px(32.0))
                                                                        .object_fit(
                                                                            gpui::ObjectFit::Contain,
                                                                        )
                                                                })
                                                                .when(!gif_shrink_inline, |i| {
                                                                    i.size_full().object_fit(
                                                                        gpui::ObjectFit::Cover,
                                                                    )
                                                                })
                                                                .into_any_element(),
                                                            None => Icon::new(Lucide::Image)
                                                                .size(px(24.0))
                                                                .color(p.accent)
                                                                .into_any_element(),
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(10.0))
                                                                .text_color(p.muted)
                                                                .child(format!(":{sc}:")),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_1()
                                                                .rounded(p.scaled_radius(rems(0.25)))
                                                                .bg(if gif_shrink_inline {
                                                                    p.accent.opacity(0.2)
                                                                } else {
                                                                    p.panel
                                                                })
                                                                .text_size(px(9.0))
                                                                .text_color(if gif_shrink_inline {
                                                                    p.accent
                                                                } else {
                                                                    p.faint
                                                                })
                                                                .child(if gif_shrink_inline {
                                                                    "Inline"
                                                                } else {
                                                                    "Full"
                                                                }),
                                                        ),
                                                )
                                        },
                                    ))
                                    .into_any_element()
                            })
                            .children(nostr_section),
                        ),
                    ),
                )
                .children(gif_credit)
                .into_any_element()
        }
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(mode_bar)
        .child(search_row)
        .children(add_custom_drawer)
        .child(body_el)
        .into_any_element()
}

/// A heading over one part of the GIFs tab.
fn gif_section_label(text: &'static str, p: &HushroomPalette) -> gpui::AnyElement {
    div()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(text)
        .into_any_element()
}

/// The GIFs tab's search of gifs.nostr.build: the starter words while the
/// box is empty, then what the search found. Picking one puts its address
/// in the message, which shows it as a picture.
fn nostr_build_gifs(
    store: &Entity<HushroomStore>,
    search_input: &Entity<kit::text::InputState>,
    p: &HushroomPalette,
    after_own: bool,
    cx: &mut App,
) -> gpui::AnyElement {
    use crate::gif_search::{STARTERS, SearchState, normalize_query};
    let typed = normalize_query(&search_input.read(cx).content).is_some();
    let s = store.read(cx);
    let state = s.gif_search.state;
    let wanted = s.gif_search.wanted.clone();
    let tiles: Vec<(String, String, Option<Arc<RenderImage>>, bool)> = s
        .gif_search
        .tiles
        .iter()
        .map(|t| {
            (
                t.hit.url.clone(),
                t.hit.title.clone(),
                t.picture.as_ref().and_then(|pic| s.images.get_picture(pic)),
                t.picture_failed,
            )
        })
        .collect();

    let starters = (!typed).then(|| {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(STARTERS.iter().map(|&word| {
                let input = search_input.clone();
                Button::new(SharedString::from(format!("gif-starter-{word}")), word)
                    .size(ButtonSize::Xs)
                    .variant(if wanted == word {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Outline
                    })
                    .on_click(move |_, _, cx| {
                        input.update(cx, |inp, cx| inp.set_content(word, cx));
                    })
            }))
    });

    let note = |text: String| {
        div()
            .w_full()
            .py_3()
            .text_center()
            .text_size(px(11.0))
            .text_color(p.muted)
            .child(text)
            .into_any_element()
    };
    let body = match state {
        SearchState::RateLimited => {
            note("Too many GIF searches right now. Try again in a minute.".into())
        }
        SearchState::Failed => {
            let st_retry = store.clone();
            div()
                .w_full()
                .py_2()
                .flex()
                .flex_col()
                .items_center()
                .gap_1p5()
                .child(note("GIF search isn't available right now.".into()))
                .child(
                    Button::new("gif-search-retry", "Retry")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Outline)
                        .on_click(move |_, _, cx| {
                            st_retry.update(cx, |s, cx| s.retry_gif_search(cx));
                        }),
                )
                .into_any_element()
        }
        _ if tiles.is_empty() && state == SearchState::Done => {
            note(format!("No GIFs found for \u{201c}{wanted}\u{201d}."))
        }
        _ if tiles.is_empty() => note("Searching\u{2026}".into()),
        _ => div()
            .w_full()
            .pr_2()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .children(tiles.into_iter().enumerate().map(
                |(ix, (url, title, picture, failed))| {
                    let st_pick = store.clone();
                    let tile = div()
                        .id(SharedString::from(format!("nostr-build-gif-{ix}")))
                        .w(px(112.0))
                        .h(px(84.0))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .overflow_hidden()
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .hover(move |st| st.border_color(p.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_pick.update(cx, |s, cx| {
                                s.insert_composer_snippet(&format!("{url} "), 0, cx);
                                s.emoji_picker = None;
                                cx.notify();
                            });
                        })
                        .child(match picture {
                            Some(ri) => img(ri)
                                .size_full()
                                .object_fit(gpui::ObjectFit::Cover)
                                .into_any_element(),
                            None if failed => div()
                                .p_1()
                                .text_size(px(10.0))
                                .text_color(p.muted)
                                .text_center()
                                .child(if title.is_empty() {
                                    "GIF".to_owned()
                                } else {
                                    title.clone()
                                })
                                .into_any_element(),
                            None => Icon::new(Lucide::Image)
                                .size(px(20.0))
                                .color(p.faint)
                                .into_any_element(),
                        });
                    if title.is_empty() {
                        tile
                    } else {
                        attach_tooltip(tile, SharedString::from(format!("nostr-build-gif-tip-{ix}")), title)
                    }
                },
            ))
            .into_any_element(),
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1p5()
        .children(after_own.then(|| gif_section_label("nostr.build", p)))
        .children(starters)
        .child(body)
        .into_any_element()
}

/// The credit nostr.build asks for wherever its GIFs are searched.
fn gif_credit(p: &HushroomPalette) -> gpui::AnyElement {
    let link = p.accent;
    div()
        .w_full()
        .flex()
        .justify_end()
        .items_center()
        .gap_1()
        .text_size(px(10.5))
        .text_color(p.muted)
        .child("GIFs from")
        .child(
            div()
                .id("nostr-build-credit")
                .text_color(link)
                .hover(|st| st.underline())
                .on_click(|_, _, _| crate::ui::browser::open(crate::gif_search::CREDIT_URL))
                .child("nostr.build"),
        )
        .into_any_element()
}

fn active_colon_query(text: &str, cursor: usize) -> Option<String> {
    let prefix = text.get(..cursor.min(text.len()))?;
    let last_token = prefix.split_whitespace().last()?;
    if last_token.starts_with("http://")
        || last_token.starts_with("https://")
        || last_token.starts_with("nostr:")
        || last_token.starts_with("staircase:")
    {
        return None;
    }
    let after_colon = last_token.strip_prefix(':')?;
    if !after_colon.contains(':')
        && after_colon
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Some(after_colon.to_owned())
    } else {
        None
    }
}

fn build_colon_candidates(
    store: &HushroomStore,
    query: &str,
    limit: usize,
) -> Vec<ColonCandidate> {
    let q = query.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    let mut seen_sc = std::collections::HashSet::new();

    // 1. Collect custom emojis, stickers, and user GIFs from CordnSnapshot
    // Pictures are converted for drawing only for the shortcodes shown.
    let mut custom_pool: Vec<(String, Option<&Arc<chat::Picture>>, &'static str)> = Vec::new();
    if let Some(ref snap) = store.app.state.cordn {
        for pack in &snap.emoji_packs {
            let label = if pack.is_sticker_pack() {
                "Sticker"
            } else {
                "Custom Emoji"
            };
            for em in &pack.emoji {
                let pic = snap.custom_emoji_pictures.get(&em.name);
                custom_pool.push((em.name.clone(), pic, label));
            }
        }
        for g in &snap.user_gifs {
            let pic = snap.custom_emoji_pictures.get(&g.shortcode);
            custom_pool.push((g.shortcode.clone(), pic, "Inline GIF"));
        }
    }

    // Sort by user's most frequently used custom emojis first
    custom_pool.sort_by_key(|(sc, _, _)| {
        let freq_rank = store
            .frequent_custom_emojis
            .iter()
            .position(|f| f.eq_ignore_ascii_case(sc))
            .unwrap_or(999);
        let prefix_rank = if !q.is_empty() && sc.to_ascii_lowercase().starts_with(&q) {
            0
        } else {
            1
        };
        (prefix_rank, freq_rank)
    });

    for (sc, picture, kind_label) in custom_pool {
        if out.len() >= limit {
            break;
        }
        let sc_low = sc.to_ascii_lowercase();
        if (q.is_empty() || sc_low.contains(&q)) && seen_sc.insert(sc_low) {
            let picture = picture.and_then(|pic| store.images.get_picture(pic));
            if picture.is_none() {
                store.images.want_expression(&sc);
            }
            out.push(ColonCandidate::Custom {
                shortcode: sc,
                picture,
                kind_label,
            });
        }
    }

    // 2. Append matching Unicode shortcodes when query is non-empty (or to fill remaining slots)
    if out.len() < limit && !q.is_empty() {
        for entry in emoji_catalog::search_shortcodes(&store.emoji_list, &q, limit - out.len()) {
            let sc_low = entry.shortcode.to_ascii_lowercase();
            if seen_sc.insert(sc_low) {
                out.push(ColonCandidate::Unicode {
                    shortcode: entry.shortcode.to_owned(),
                    glyph: entry.glyph.to_owned(),
                });
            }
        }
    }

    out
}

fn accept_active_autocomplete(store: &mut HushroomStore, cx: &mut Context<HushroomStore>) {
    let suggestions = store.app.state.mention_suggestions();
    if !suggestions.is_empty() {
        let idx = store.autocomplete_idx.min(suggestions.len() - 1);
        let cand = &suggestions[idx];
        let insert = format!("{}{} ", cand.sigil(), cand.name);
        apply_mention_insertion(store, &insert, cx);
        return;
    }
    let (current, cursor) = {
        let inp = store.composer_input.read(cx);
        let txt = inp.content.to_string();
        let cur = inp.cursor_offset().min(txt.len());
        (txt, cur)
    };
    if let Some(q) = active_colon_query(&current, cursor) {
        let candidates = build_colon_candidates(store, &q, 8);
        if !candidates.is_empty() {
            let idx = store.autocomplete_idx.min(candidates.len() - 1);
            match &candidates[idx] {
                ColonCandidate::Custom { shortcode, .. } => {
                    let sc = shortcode.clone();
                    store.record_custom_emoji_use(&sc);
                    apply_colon_emoji_insertion(store, &format!(":{sc}:"), cx);
                }
                ColonCandidate::Unicode { glyph, .. } => {
                    let g = glyph.clone();
                    apply_colon_emoji_insertion(store, &g, cx);
                }
            }
        }
    }
}

fn apply_mention_insertion(
    store: &mut HushroomStore,
    mention_text: &str,
    cx: &mut Context<HushroomStore>,
) {
    let (current, cursor) = {
        let inp = store.composer_input.read(cx);
        let txt = inp.content.to_string();
        let cur = inp.cursor_offset().min(txt.len());
        (txt, cur)
    };
    if let Some((start, _, q)) = mention::query(&current, cursor) {
        let end = (start + 1 + q.len()).min(current.len());
        let mut next = String::with_capacity(current.len() + mention_text.len());
        next.push_str(&current[..start]);
        next.push_str(mention_text);
        let new_cursor = next.len();
        next.push_str(&current[end..]);
        store.composer_input.update(cx, |inp, cx| {
            inp.set_content(next.clone(), cx);
            inp.move_to(new_cursor, cx);
        });
        store.dispatch(Action::SetDraft(next), cx);
        store.dispatch(Action::MentionQuery(None), cx);
    }
}

fn apply_colon_emoji_insertion(
    store: &mut HushroomStore,
    replacement: &str,
    cx: &mut Context<HushroomStore>,
) {
    let (current, cursor) = {
        let inp = store.composer_input.read(cx);
        let txt = inp.content.to_string();
        let cur = inp.cursor_offset().min(txt.len());
        (txt, cur)
    };
    let prefix = &current[..cursor];
    if let Some(colon_pos) = prefix.rfind(':') {
        let mut next = current[..colon_pos].to_owned();
        next.push_str(replacement);
        next.push(' ');
        let new_cursor = next.len();
        next.push_str(&current[cursor..]);
        store.composer_input.update(cx, |inp, cx| {
            inp.set_content(next.clone(), cx);
            inp.move_to(new_cursor, cx);
        });
        store.dispatch(Action::SetDraft(next), cx);
    }
}
