use std::time::Duration;

use anthos_core::Instant;

use gpui::{Context, EntityInputHandler, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window};

use super::actions::{
    Backspace, Copy, Cut, Delete, DeleteWordLeft, DeleteWordRight, Enter, Paste, Redo, Undo,
};
use super::state::{HistoryRecord, InputState, SelectionGranularity};

impl InputState {
    // Undo / Redo history
    pub fn push_history(&mut self) {
        let now = Instant::now();
        let should_coalesce = self
            .last_edit_time
            .map(|t| now.duration_since(t) < Duration::from_millis(600))
            .unwrap_or(false);

        if !should_coalesce || self.undo_stack.is_empty() {
            self.undo_stack.push(HistoryRecord {
                content: self.content.clone(),
                cursor: self.cursor_offset(),
            });
            if self.undo_stack.len() > 100 {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
        self.last_edit_time = Some(now);
    }

    pub fn undo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(record) = self.undo_stack.pop() {
            self.redo_stack.push(HistoryRecord {
                content: self.content.clone(),
                cursor: self.cursor_offset(),
            });
            self.content = record.content;
            let cursor = record.cursor.min(self.content.len());
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
            self.pause_blinking(cx);
            cx.notify();
            self.trigger_change(window, cx);
        }
    }

    pub fn redo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(record) = self.redo_stack.pop() {
            self.undo_stack.push(HistoryRecord {
                content: self.content.clone(),
                cursor: self.cursor_offset(),
            });
            self.content = record.content;
            let cursor = record.cursor.min(self.content.len());
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
            self.pause_blinking(cx);
            cx.notify();
            self.trigger_change(window, cx);
        }
    }

    pub(super) fn trigger_change(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_change {
            let val = self.content.to_string();
            let cb_fn = cb.clone();
            window.defer(cx, move |window, cx| {
                cb_fn(val, window, cx);
            });
        }
    }

    // Editing action handlers
    pub(super) fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        if self.selected_range.is_empty() && self.cursor_offset() == 0 && self.chromeless {
            cx.propagate();
            return;
        }
        self.push_history();
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            if cursor > 0 {
                let prev = self.previous_boundary(cursor);
                let mut next = self.content.to_string();
                next.drain(prev..cursor);
                self.content = next.into();
                self.selected_range = prev..prev;
                self.selection_reversed = false;
            }
        } else {
            let mut next = self.content.to_string();
            next.drain(self.selected_range.clone());
            let cursor = self.selected_range.start;
            self.content = next.into();
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
        }
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    pub(super) fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        if self.selected_range.is_empty()
            && self.cursor_offset() >= self.content.len()
            && self.chromeless
        {
            cx.propagate();
            return;
        }
        self.push_history();
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            if cursor < self.content.len() {
                let next_idx = self.next_boundary(cursor);
                let mut next = self.content.to_string();
                next.drain(cursor..next_idx);
                self.content = next.into();
            }
        } else {
            let mut next = self.content.to_string();
            next.drain(self.selected_range.clone());
            let cursor = self.selected_range.start;
            self.content = next.into();
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
        }
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    pub(super) fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        if self.selected_range.is_empty() && self.cursor_offset() == 0 && self.chromeless {
            cx.propagate();
            return;
        }
        self.push_history();
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let prev = self.previous_word_boundary(cursor);
            let mut next = self.content.to_string();
            next.drain(prev..cursor);
            self.content = next.into();
            self.selected_range = prev..prev;
            self.selection_reversed = false;
        } else {
            let mut next = self.content.to_string();
            next.drain(self.selected_range.clone());
            let cursor = self.selected_range.start;
            self.content = next.into();
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
        }
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    pub(super) fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        if self.selected_range.is_empty()
            && self.cursor_offset() >= self.content.len()
            && self.chromeless
        {
            cx.propagate();
            return;
        }
        self.push_history();
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let next_idx = self.next_word_boundary(cursor);
            let mut next = self.content.to_string();
            next.drain(cursor..next_idx);
            self.content = next.into();
        } else {
            let mut next = self.content.to_string();
            next.drain(self.selected_range.clone());
            let cursor = self.selected_range.start;
            self.content = next.into();
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
        }
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    pub(super) fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            if !self.read_only && !self.disabled {
                if self.code_mode {
                    let cur = self.cursor_offset().min(self.content.len());
                    let prefix = &self.content[..cur];
                    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
                    let line_before = &prefix[line_start..];
                    let leading_ws: String = line_before
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .collect();
                    let trimmed = line_before.trim_end();
                    let extra = if trimmed.ends_with('{')
                        || trimmed.ends_with('(')
                        || trimmed.ends_with('[')
                    {
                        "    "
                    } else {
                        ""
                    };
                    let insertion = format!("\n{leading_ws}{extra}");
                    self.replace_text_in_range(None, &insertion, window, cx);
                } else {
                    self.replace_text_in_range(None, "\n", window, cx);
                }
            }
        } else if let Some(cb) = &self.on_submit {
            let val = self.content.to_string();
            let cb_fn = cb.clone();
            window.defer(cx, move |window, cx| {
                cb_fn(val, window, cx);
            });
        } else if self.chromeless {
            cx.propagate();
        }
    }

    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        if let Some(clipboard) = cx.read_from_clipboard() {
            if let Some(text) = clipboard.text() {
                self.replace_text_in_range(None, &text, window, cx);
            }
        }
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            let text = self.content[self.selected_range.clone()].to_string();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.read_only {
            return;
        }
        if !self.selected_range.is_empty() {
            if !self.masked {
                let text = self.content[self.selected_range.clone()].to_string();
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.disabled && !self.read_only {
            self.undo_action(window, cx);
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.disabled && !self.read_only {
            self.redo_action(window, cx);
        }
    }

    // Mouse handlers
    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        self.context_menu_pos = None;

        let index = self.index_for_mouse_position(event.position);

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
            self.selection_anchor_word = None;
            self.move_to(index, cx);
        }
    }

    pub(super) fn on_mouse_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position);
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
        if self.is_selecting && !self.disabled {
            let index = self.index_for_mouse_position(event.position);
            match self.selection_granularity {
                SelectionGranularity::Character => {
                    self.select_to(index, cx);
                }
                SelectionGranularity::Word => {
                    if let Some(anchor) = self.selection_anchor_word.clone() {
                        let word = self.word_range_at(index);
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
                    if let Some(anchor) = self.selection_anchor_word.clone() {
                        let line = self.line_range_at(index);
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
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }
}
