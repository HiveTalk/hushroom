use std::sync::Arc;

use anthos_core::ActiveTheme;
use gpui::{
    prelude::*, px, Context, CursorStyle, EntityInputHandler, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, Render, Styled, Window,
};

use super::element::TextCanvasElement;
use super::state::InputState;

impl Render for InputState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.disabled;
        let is_multiline = self.multiline;
        let is_chromeless = self.chromeless;
        let is_code_mode = self.code_mode;
        let theme = cx.theme().clone();

        let context_menu = self.context_menu_pos.map(|pos| {
            let undo_empty = self.undo_stack.is_empty();
            let redo_empty = self.redo_stack.is_empty();
            let has_selection = !self.selected_range.is_empty();
            let has_content = !self.content.is_empty();
            let is_masked = self.masked;
            let is_disabled = self.disabled || self.read_only;

            let make_item = |label: &'static str,
                             shortcut: &'static str,
                             enabled: bool,
                             action: Arc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
                let theme = theme.clone();
                let mut d = gpui::div()
                    .h(px(32.0))
                    .px_2()
                    .rounded(theme.radius_sm())
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_between();
                if enabled {
                    d = d
                        .cursor_pointer()
                        .text_color(theme.popover_foreground)
                        .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.context_menu_pos = None;
                                action(this, window, cx);
                            }),
                        );
                } else {
                    d = d
                        .text_color(theme.muted_foreground.opacity(0.5))
                        .cursor_not_allowed();
                }
                d.child(label).child(
                    gpui::div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(shortcut),
                )
            };

            let menu = gpui::div()
                .absolute()
                .top(pos.y)
                .left(pos.x)
                .w(px(180.0))
                .p_1()
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius_md())
                .shadow_md()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.context_menu_pos = None;
                    cx.notify();
                }))
                .child(make_item(
                    "Undo",
                    "Ctrl+Z",
                    !undo_empty && !is_disabled,
                    Arc::new(|this, window, cx| this.undo_action(window, cx)),
                ))
                .child(make_item(
                    "Redo",
                    "Ctrl+Y",
                    !redo_empty && !is_disabled,
                    Arc::new(|this, window, cx| this.redo_action(window, cx)),
                ))
                .child(gpui::div().h_px().my_1().bg(theme.border))
                .child(make_item(
                    "Cut",
                    "Ctrl+X",
                    has_selection && !is_masked && !is_disabled,
                    Arc::new(|this, window, cx| {
                        if !this.selected_range.is_empty() && !this.masked {
                            let text = this.content[this.selected_range.clone()].to_string();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            let mut next = this.content.to_string();
                            next.drain(this.selected_range.clone());
                            let cursor = this.selected_range.start;
                            this.content = next.into();
                            this.selected_range = cursor..cursor;
                            this.selection_reversed = false;
                            this.pause_blinking(cx);
                            cx.notify();
                            this.trigger_change(window, cx);
                        }
                    }),
                ))
                .child(make_item(
                    "Copy",
                    "Ctrl+C",
                    has_selection && !is_masked,
                    Arc::new(|this, _, cx| {
                        if !this.selected_range.is_empty() && !this.masked {
                            let text = this.content[this.selected_range.clone()].to_string();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }),
                ))
                .child(make_item(
                    "Paste",
                    "Ctrl+V",
                    !is_disabled,
                    Arc::new(|this, window, cx| {
                        if let Some(clip) = cx.read_from_clipboard()
                            && let Some(text) = clip.text()
                        {
                            let cursor = this.cursor_offset();
                            let mut next = this.content.to_string();
                            next.insert_str(cursor, &text);
                            let new_cursor = cursor + text.len();
                            this.content = next.into();
                            this.selected_range = new_cursor..new_cursor;
                            this.selection_reversed = false;
                            this.pause_blinking(cx);
                            cx.notify();
                            this.trigger_change(window, cx);
                        }
                    }),
                ))
                .child(gpui::div().h_px().my_1().bg(theme.border))
                .child(make_item(
                    "Select All",
                    "Ctrl+A",
                    has_content,
                    Arc::new(|this, _, cx| this.select_all(cx)),
                ));

            gpui::deferred(menu)
        });

        gpui::div()
            .key_context("AnthosInput")
            .track_focus(&self.focus_handle(cx))
            .when(!is_multiline && !is_chromeless, |d| d.size_full())
            .when(!is_multiline && is_chromeless, |d| d.w_full())
            .when(is_multiline, |d| d.w_full().flex().flex_col().flex_grow(1.0))
            .cursor(if disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all_action))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_right_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .when(!is_multiline && !is_chromeless, |d| {
                d.on_key_down(cx.listener(|_this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "tab" {
                        if event.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    }
                }))
            })
            .when(is_code_mode, |d| {
                d.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let ks = &event.keystroke;
                    if ks.key == "tab"
                        && !ks.modifiers.control
                        && !ks.modifiers.platform
                        && !ks.modifiers.alt
                    {
                        if !this.read_only && !this.disabled {
                            if ks.modifiers.shift {
                                let cur = this.cursor_offset().min(this.content.len());
                                let line_start =
                                    this.content[..cur].rfind('\n').map(|i| i + 1).unwrap_or(0);
                                let line_slice = &this.content[line_start..];
                                let spaces = line_slice
                                    .bytes()
                                    .take(4)
                                    .take_while(|b| *b == b' ')
                                    .count();
                                if spaces > 0 {
                                    this.push_history();
                                    let mut next = this.content.to_string();
                                    next.drain(line_start..line_start + spaces);
                                    let new_cur = cur.saturating_sub(spaces).max(line_start);
                                    this.content = next.into();
                                    this.selected_range = new_cur..new_cur;
                                    this.selection_reversed = false;
                                    this.pause_blinking(cx);
                                    cx.notify();
                                    this.trigger_change(window, cx);
                                }
                            } else {
                                this.replace_text_in_range(None, "    ", window, cx);
                            }
                        }
                        cx.stop_propagation();
                    } else if ks.key == "s"
                        && (ks.modifiers.control || ks.modifiers.platform)
                        && let Some(cb) = &this.on_save
                    {
                        let val = this.content.to_string();
                        let cb_fn = cb.clone();
                        window.defer(cx, move |window, cx| {
                            cb_fn(val, window, cx);
                        });
                        cx.stop_propagation();
                    }
                }))
            })
            .child(TextCanvasElement { input: cx.entity() })
            .children(context_menu)
    }
}
