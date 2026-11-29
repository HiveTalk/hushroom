use std::ops::Range;
use std::sync::Arc;

use anthos_buffer::{BufferSnapshot, SnippetSession, VimEffect, VimMode, VimTextObject};
use gpui::{ClipboardItem, Context, KeyDownEvent, Window};

use super::CodeEditorState;

/// Optional CST text-object callback resolved from the host's [`anthos_syntax::SyntaxMap`].
pub type TextObjectResolver =
    Arc<dyn Fn(&BufferSnapshot, usize, VimTextObject) -> Option<Range<usize>> + Send + Sync>;

/// GPUI editing actions intercepted when modal Vim mode is active outside `Insert` mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NonInsertVimAction {
    Backspace,
    Enter,
    DeleteIgnore,
}

impl CodeEditorState {
    pub fn set_vim_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.vim_enabled != enabled {
            self.vim_enabled = enabled;
            self.vim_state.clear_pending();
            self.vim_state.mode = VimMode::Normal;
            cx.notify();
        }
    }

    /// Expands a snippet template into `selected_range` (or cursor) using bias-anchored tabstops
    /// and selects the first placeholder (`$1`, falling back to `$0`).
    pub fn insert_snippet(
        &mut self,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let replace_range = self.selected_range.clone();
        let (session, first_range) = self.buffer.update(cx, |buf, cx| {
            let res = SnippetSession::insert(buf, replace_range, template);
            cx.notify();
            res
        });
        self.active_snippet = Some(session);
        self.select_byte_range(first_range, cx);
        self.trigger_change(window, cx);
    }

    /// Steps active snippet tabstops forward (`Tab`) or backward (`Shift+Tab`).
    pub fn step_snippet_tabstop(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        let Some(sess) = self.active_snippet.as_mut() else {
            return false;
        };
        let snap = self.buffer.read(cx).snapshot();
        let next = if backward {
            sess.prev_tabstop(&snap)
        } else {
            sess.next_tabstop(&snap)
        };
        match next {
            Some(range) => {
                self.select_byte_range(range, cx);
                true
            }
            None if !backward => {
                self.active_snippet = None;
                cx.notify();
                false
            }
            None => false,
        }
    }

    pub(super) fn handle_non_insert_vim_action(
        &mut self,
        action: NonInsertVimAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.vim_enabled || self.vim_state.mode == VimMode::Insert {
            return false;
        }
        match action {
            NonInsertVimAction::Backspace => {
                self.apply_vim_token("h", false, window, cx);
                true
            }
            NonInsertVimAction::Enter => {
                self.apply_vim_token("j", false, window, cx);
                true
            }
            NonInsertVimAction::DeleteIgnore => true,
        }
    }

    pub(super) fn handle_vim_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.vim_enabled {
            return false;
        }
        let ks = &event.keystroke;
        if ks.modifiers.alt || ks.modifiers.platform {
            return false;
        }
        let is_ctrl_r = ks.modifiers.control && (ks.key == "r" || ks.key == "R");
        if ks.modifiers.control && !is_ctrl_r {
            return false;
        }
        if self.vim_state.mode == VimMode::Insert && ks.key != "escape" {
            return false;
        }

        let owned_upper;
        let key_token: &str = if ks.key == "escape" {
            "escape"
        } else if is_ctrl_r {
            "r"
        } else if let Some(kc) = ks
            .key_char
            .as_deref()
            .filter(|s| !s.is_empty() && !ks.modifiers.control)
        {
            kc
        } else if ks.key.len() == 1 && ks.key.is_ascii() {
            if ks.modifiers.shift {
                owned_upper = ks.key.to_ascii_uppercase();
                &owned_upper
            } else {
                ks.key.as_str()
            }
        } else if matches!(ks.key.as_str(), "left" | "right" | "up" | "down") {
            ks.key.as_str()
        } else {
            return false;
        };

        self.apply_vim_token(key_token, is_ctrl_r, window, cx)
    }

    fn apply_vim_token(
        &mut self,
        key_token: &str,
        is_ctrl_r: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cur = self.cursor_offset();
        let sel = self.selected_range.clone();
        let resolver = self.text_object_resolver.clone();
        let snap_for_obj = self.buffer.read(cx).snapshot();
        let obj_fn = |off: usize, obj: VimTextObject| -> Option<Range<usize>> {
            resolver.as_ref().and_then(|r| r(&snap_for_obj, off, obj))
        };

        let mut vim = std::mem::take(&mut self.vim_state);
        let effect = self.buffer.update(cx, |buf, _| {
            vim.handle_key(key_token, is_ctrl_r, buf, cur, sel, Some(&obj_fn))
        });
        self.vim_state = vim;

        let Some(effect) = effect else {
            return self.vim_state.mode != VimMode::Insert;
        };
        match effect {
            VimEffect::MoveCursor(off) => self.move_to(off, cx),
            VimEffect::SetSelection { range, reversed } => {
                let (s, e, row) = {
                    let snap = self.buffer.read(cx).snapshot();
                    let s = snap.clip_offset(range.start.min(snap.len()), crate::code_buffer::Bias::Left);
                    let e = snap.clip_offset(range.end.min(snap.len()), crate::code_buffer::Bias::Left).max(s);
                    let cur_pt = if reversed { s } else { e };
                    (s, e, snap.offset_to_point(cur_pt).row)
                };
                self.selected_range = s..e;
                self.selection_reversed = reversed;
                self.pending_reveal_row = Some(row);
                self.pause_blinking(cx);
                cx.notify();
            }
            VimEffect::ModeChanged(_) => {
                self.pause_blinking(cx);
                cx.notify();
            }
            VimEffect::BufferEdited { cursor } => {
                self.buffer.update(cx, |_, cx| cx.notify());
                self.marked_range = None;
                self.move_to(cursor, cx);
                self.trigger_change(window, cx);
            }
            VimEffect::Yanked(txt) => {
                cx.write_to_clipboard(ClipboardItem::new_string(txt));
                cx.notify();
            }
        }
        true
    }
}
