use std::sync::Arc;

use anthos_core::ActiveTheme;
use gpui::{
    prelude::*, px, Context, CursorStyle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, Render, Styled, Window,
};

use super::canvas::CodeEditorCanvas;
use super::CodeEditorState;
use crate::input::{Copy, Cut, Paste};

impl Render for CodeEditorState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let context_menu = self.context_menu_pos.map(|pos| {
            let (can_undo, can_redo, has_content) = {
                let b = self.buffer.read(cx);
                (b.can_undo(), b.can_redo(), !b.is_empty())
            };
            let has_selection = !self.selected_range.is_empty();
            let ro = self.read_only;

            let make_item = |label: &'static str,
                             shortcut: &'static str,
                             enabled: bool,
                             action: Arc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
                let theme = theme.clone();
                let mut d = gpui::div()
                    .h(px(30.0))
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
                    can_undo && !ro,
                    Arc::new(|this, w, cx| this.undo_action(w, cx)),
                ))
                .child(make_item(
                    "Redo",
                    "Ctrl+Y",
                    can_redo && !ro,
                    Arc::new(|this, w, cx| this.redo_action(w, cx)),
                ))
                .child(gpui::div().h_px().my_1().bg(theme.border))
                .child(make_item(
                    "Cut",
                    "Ctrl+X",
                    has_selection && !ro,
                    Arc::new(|this, w, cx| this.cut(&Cut, w, cx)),
                ))
                .child(make_item(
                    "Copy",
                    "Ctrl+C",
                    has_selection,
                    Arc::new(|this, w, cx| this.copy(&Copy, w, cx)),
                ))
                .child(make_item(
                    "Paste",
                    "Ctrl+V",
                    !ro,
                    Arc::new(|this, w, cx| this.paste(&Paste, w, cx)),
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
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .cursor(CursorStyle::IBeam)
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
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                if this.vim_enabled && this.handle_vim_key_down(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if ks.key == "escape" && this.active_snippet.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if ks.key == "tab"
                    && !ks.modifiers.control
                    && !ks.modifiers.platform
                    && !ks.modifiers.alt
                {
                    if this.step_snippet_tabstop(ks.modifiers.shift, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    this.indent_or_outdent(ks.modifiers.shift, window, cx);
                    cx.stop_propagation();
                } else if ks.key == "s"
                    && (ks.modifiers.control || ks.modifiers.platform)
                    && let Some(cb) = &this.on_save
                {
                    let buf = this.buffer.clone();
                    let cb_fn = cb.clone();
                    window.defer(cx, move |window, cx| {
                        cb_fn(&buf, window, cx);
                    });
                    cx.stop_propagation();
                }
            }))
            .child(CodeEditorCanvas {
                editor: cx.entity(),
            })
            .children(context_menu)
    }
}
