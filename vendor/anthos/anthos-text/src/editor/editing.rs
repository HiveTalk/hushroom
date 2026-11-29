use std::ops::Range;

use gpui::{Context, EntityInputHandler, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window};

use super::navigation::{
    line_range_at_in, next_boundary_in, next_word_boundary_in, previous_boundary_in,
    previous_word_boundary_in, word_range_at_in,
};
use super::vim_snippet_ops::NonInsertVimAction;
use super::CodeEditorState;
use crate::code_buffer::{Bias, Point};
use crate::input::{
    Backspace, Copy, Cut, Delete, DeleteWordLeft, DeleteWordRight, Enter, Paste, Redo,
    SelectionGranularity, Undo,
};

impl CodeEditorState {
    pub(super) fn delete_range_interactive(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || range.is_empty() {
            return;
        }
        let start = range.start;
        self.buffer.update(cx, |buf, cx| {
            buf.edit_interactive([(range, "")]);
            cx.notify();
        });
        let row = self.buffer.read(cx).snapshot().offset_to_point(start).row;
        self.selected_range = start..start;
        self.selection_reversed = false;
        self.marked_range = None;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    pub fn undo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let restored = self.buffer.update(cx, |buf, cx| {
            let off = buf.undo_with_cursor();
            if off.is_some() {
                cx.notify();
            }
            off
        });
        if let Some(cursor) = restored {
            let row = self.buffer.read(cx).snapshot().offset_to_point(cursor).row;
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
            self.marked_range = None;
            self.pending_reveal_row = Some(row);
            self.pause_blinking(cx);
            cx.notify();
            self.trigger_change(window, cx);
        }
    }

    pub fn redo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let restored = self.buffer.update(cx, |buf, cx| {
            let off = buf.redo_with_cursor();
            if off.is_some() {
                cx.notify();
            }
            off
        });
        if let Some(cursor) = restored {
            let row = self.buffer.read(cx).snapshot().offset_to_point(cursor).row;
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
            self.marked_range = None;
            self.pending_reveal_row = Some(row);
            self.pause_blinking(cx);
            cx.notify();
            self.trigger_change(window, cx);
        }
    }

    pub(super) fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only
            || self.handle_non_insert_vim_action(NonInsertVimAction::Backspace, window, cx)
        {
            return;
        }
        if self.has_multiple_cursors() {
            self.apply_multi_backspace(window, cx);
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let range = if self.selected_range.is_empty() {
            let cur = self.cursor_offset();
            let prev = previous_boundary_in(&self.buffer.read(cx).snapshot(), cur);
            prev..cur
        } else {
            self.selected_range.clone()
        };
        self.delete_range_interactive(range, window, cx);
    }

    pub(super) fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only
            || self.handle_non_insert_vim_action(NonInsertVimAction::DeleteIgnore, window, cx)
        {
            return;
        }
        if self.has_multiple_cursors() {
            self.apply_multi_delete(window, cx);
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let range = if self.selected_range.is_empty() {
            let cur = self.cursor_offset();
            let next = next_boundary_in(&self.buffer.read(cx).snapshot(), cur);
            cur..next
        } else {
            self.selected_range.clone()
        };
        self.delete_range_interactive(range, window, cx);
    }

    pub(super) fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only
            || self.handle_non_insert_vim_action(NonInsertVimAction::DeleteIgnore, window, cx)
        {
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let range = if self.selected_range.is_empty() {
            let cur = self.cursor_offset();
            let prev = previous_word_boundary_in(&self.buffer.read(cx).snapshot(), cur);
            prev..cur
        } else {
            self.selected_range.clone()
        };
        self.delete_range_interactive(range, window, cx);
    }

    pub(super) fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only
            || self.handle_non_insert_vim_action(NonInsertVimAction::DeleteIgnore, window, cx)
        {
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let range = if self.selected_range.is_empty() {
            let cur = self.cursor_offset();
            let next = next_word_boundary_in(&self.buffer.read(cx).snapshot(), cur);
            cur..next
        } else {
            self.selected_range.clone()
        };
        self.delete_range_interactive(range, window, cx);
    }

    pub(super) fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only
            || self.handle_non_insert_vim_action(NonInsertVimAction::Enter, window, cx)
        {
            return;
        }
        let insertion = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let line_start = snap.point_to_offset(Point::new(pt.row, 0));
            let line_before: String = snap.text_for_range(line_start..cur).collect();
            let leading_ws: String = line_before
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let trimmed = line_before.trim_end();
            let extra =
                if trimmed.ends_with('{') || trimmed.ends_with('(') || trimmed.ends_with('[') {
                    "    "
                } else {
                    ""
                };
            format!("\n{leading_ws}{extra}")
        };
        self.replace_text_in_range(None, &insertion, window, cx);
    }

    pub(super) fn indent_or_outdent(
        &mut self,
        outdent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if !outdent {
            self.replace_text_in_range(None, "    ", window, cx);
            return;
        }
        self.clamp_selection_to_buffer(cx);
        let (line_start, spaces, cur) = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let ls = snap.point_to_offset(Point::new(pt.row, 0));
            let le = snap.point_to_offset(Point::new(pt.row, snap.line_len(pt.row).min(8)));
            let head: String = snap.text_for_range(ls..le).collect();
            let sp = head.bytes().take(4).take_while(|b| *b == b' ').count();
            (ls, sp, cur)
        };
        if spaces > 0 {
            self.buffer.update(cx, |buf, cx| {
                buf.edit_interactive([(line_start..line_start + spaces, "")]);
                cx.notify();
            });
            let next_cur = cur.saturating_sub(spaces).max(line_start);
            self.selected_range = next_cur..next_cur;
            self.selection_reversed = false;
            self.pause_blinking(cx);
            cx.notify();
            self.trigger_change(window, cx);
        }
    }

    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(clip) = cx.read_from_clipboard()
            && let Some(text) = clip.text()
        {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.clamp_selection_to_buffer(cx);
        if !self.selected_range.is_empty() {
            let text: String = self
                .buffer
                .read(cx)
                .snapshot()
                .text_for_range(self.selected_range.clone())
                .collect();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.clamp_selection_to_buffer(cx);
        if !self.selected_range.is_empty() {
            let text: String = self
                .buffer
                .read(cx)
                .snapshot()
                .text_for_range(self.selected_range.clone())
                .collect();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.undo_action(window, cx);
    }

    pub(super) fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.redo_action(window, cx);
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        self.context_menu_pos = None;

        let index = self.index_for_mouse_position(event.position, cx);
        if event.modifiers.alt && !event.modifiers.shift {
            self.is_selecting = false;
            self.toggle_alt_cursor(index, cx);
            return;
        }
        self.clear_extra_cursors(cx);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else if event.click_count == 2 {
            self.selection_granularity = SelectionGranularity::Word;
            self.select_word_at(index, cx);
        } else if event.click_count >= 3 {
            self.selection_granularity = SelectionGranularity::Line;
            self.select_line_at(index, cx);
        } else {
            self.selection_granularity = SelectionGranularity::Character;
            self.selection_anchor = None;
            self.move_to(index, cx);
        }
    }

    pub(super) fn on_mouse_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position, cx);
        if !self.selected_range.contains(&index) {
            self.move_to(index, cx);
        }
        self.context_menu_pos = Some(event.position);
        cx.notify();
    }

    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_selecting {
            return;
        }
        let index = self.index_for_mouse_position(event.position, cx);
        match self.selection_granularity {
            SelectionGranularity::Character => self.select_to(index, cx),
            SelectionGranularity::Word => {
                if let Some(anchor) = self.selection_anchor.clone() {
                    let word = word_range_at_in(&self.buffer.read(cx).snapshot(), index);
                    if index < anchor.start {
                        self.selected_range = word.start..anchor.end;
                        self.selection_reversed = true;
                    } else {
                        self.selected_range = anchor.start..word.end;
                        self.selection_reversed = false;
                    }
                    self.pause_blinking(cx);
                    cx.notify();
                } else {
                    self.select_to(index, cx);
                }
            }
            SelectionGranularity::Line => {
                if let Some(anchor) = self.selection_anchor.clone() {
                    let line = line_range_at_in(&self.buffer.read(cx).snapshot(), index);
                    if line.start < anchor.start {
                        self.selected_range = line.start..anchor.end;
                        self.selection_reversed = true;
                    } else {
                        self.selected_range = anchor.start..line.end;
                        self.selection_reversed = false;
                    }
                    self.pause_blinking(cx);
                    cx.notify();
                } else {
                    self.select_line_at(index, cx);
                }
            }
        }
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }
}
