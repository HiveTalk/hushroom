use std::ops::Range;

use gpui::{px, Context, Pixels, Point, Window};
use unicode_segmentation::UnicodeSegmentation;

use super::actions::{
    Down, End, Home, Left, Right, SelectAll, SelectDown, SelectEnd, SelectHome, SelectLeft,
    SelectRight, SelectUp, SelectWordLeft, SelectWordRight, Up, WordLeft, WordRight,
};
use super::state::InputState;

impl InputState {
    // Boundary helpers
    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| if idx < offset { Some(idx) } else { None })
            .unwrap_or(0)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| if idx > offset { Some(idx) } else { None })
            .unwrap_or(self.content.len())
    }

    pub fn previous_word_boundary(&self, offset: usize) -> usize {
        let mut prev = 0;
        for (idx, _) in self.content.split_word_bound_indices() {
            if idx >= offset {
                return prev;
            }
            prev = idx;
        }
        prev
    }

    pub fn next_word_boundary(&self, offset: usize) -> usize {
        for (idx, word) in self.content.split_word_bound_indices() {
            let end = idx + word.len();
            if end > offset {
                return end;
            }
        }
        self.content.len()
    }

    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let content_len = self.content.len();
        if content_len == 0 {
            return 0..0;
        }
        for (idx, word) in self.content.split_word_bound_indices() {
            let word_end = idx + word.len();
            if offset >= idx
                && (offset < word_end || (offset == word_end && word_end == content_len))
            {
                return idx..word_end;
            }
        }
        0..content_len
    }

    pub fn select_word_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let range = self.word_range_at(offset);
        self.selected_range = range.clone();
        self.selection_reversed = false;
        self.selection_anchor_word = Some(range);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub fn line_range_at(&self, offset: usize) -> Range<usize> {
        let len = self.content.len();
        if len == 0 {
            return 0..0;
        }
        let clamped = offset.min(len);
        let start = self.content[..clamped].rfind('\n').map_or(0, |i| i + 1);
        let end = self.content[clamped..]
            .find('\n')
            .map_or(len, |i| (clamped + i + 1).min(len));
        start..end
    }

    pub fn select_line_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let range = self.line_range_at(offset);
        self.selected_range = range.clone();
        self.selection_reversed = false;
        self.selection_anchor_word = Some(range);
        self.pause_blinking(cx);
        cx.notify();
    }

    // UTF conversions
    pub fn offset_from_utf16(&self, offset_utf16: usize) -> usize {
        Self::offset_from_utf16_str(&self.content, offset_utf16)
    }

    pub fn offset_to_utf16(&self, byte_offset: usize) -> usize {
        Self::offset_to_utf16_str(&self.content, byte_offset)
    }

    pub fn offset_from_utf16_str(content: &str, offset_utf16: usize) -> usize {
        let mut utf16_count = 0;
        for (byte_offset, ch) in content.char_indices() {
            if utf16_count >= offset_utf16 {
                return byte_offset;
            }
            utf16_count += ch.len_utf16();
        }
        content.len()
    }

    pub fn offset_to_utf16_str(content: &str, byte_offset: usize) -> usize {
        let byte_offset = byte_offset.min(content.len());
        content[..byte_offset]
            .chars()
            .map(|c| c.len_utf16())
            .sum()
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    pub fn to_display_offset(&self, content_byte_offset: usize) -> usize {
        if !self.masked {
            content_byte_offset.min(self.content.len())
        } else {
            let char_count = self.content[..content_byte_offset.min(self.content.len())]
                .chars()
                .count();
            char_count * "•".len()
        }
    }

    pub fn from_display_offset(&self, display_byte_offset: usize) -> usize {
        if !self.masked {
            display_byte_offset.min(self.content.len())
        } else {
            let bullet_len = "•".len();
            let char_index = display_byte_offset / bullet_len;
            self.content
                .char_indices()
                .nth(char_index)
                .map(|(idx, _)| idx)
                .unwrap_or(self.content.len())
        }
    }

    pub fn display_string(&self) -> String {
        if self.content.is_empty() {
            self.placeholder.to_string()
        } else if self.masked {
            "•".repeat(self.content.chars().count())
        } else {
            self.content.to_string()
        }
    }

    pub fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds.as_ref() else {
            return 0;
        };
        if self.content.is_empty() {
            return 0;
        }
        if self.multiline && !self.last_lines.is_empty() {
            let lh = self.last_line_height.max(px(1.0));
            let rel_y = (position.y - bounds.top()).max(px(0.0));
            let row = ((rel_y / lh).floor() as usize).min(self.last_lines.len() - 1);
            let (seg_start, _seg_end, seg_line) = &self.last_lines[row];
            let rel_x = (position.x - bounds.left()).max(px(0.0));
            let local_idx = seg_line.closest_index_for_x(rel_x);
            return self.from_display_offset(*seg_start + local_idx);
        }
        let Some(line) = self.last_layout.as_ref() else {
            return 0;
        };
        let rel_x = position.x - bounds.left() + self.scroll_x;
        let display_idx = line.closest_index_for_x(rel_x);
        self.from_display_offset(display_idx)
    }

    // Navigation & selection action handlers
    pub(super) fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            if self.cursor_offset() == 0 && self.chromeless {
                cx.propagate();
                return;
            }
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            if self.cursor_offset() >= self.content.len() && self.chromeless {
                cx.propagate();
                return;
            }
            self.move_to(self.next_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.previous_word_boundary(self.cursor_offset());
        self.move_to(target, cx);
    }

    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.next_word_boundary(self.cursor_offset());
        self.move_to(target, cx);
    }

    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            if self.chromeless {
                cx.propagate();
                return;
            }
            self.move_to(0, cx);
        } else {
            let cursor = self.cursor_offset().min(self.content.len());
            let src = self.content.as_ref();
            if let Some(nl_idx) = src[..cursor].rfind('\n') {
                let line_before_nl = src[..nl_idx].rfind('\n').map_or(0, |i| i + 1);
                let col = cursor - (nl_idx + 1);
                let mut target = (line_before_nl + col).min(nl_idx);
                while target > line_before_nl && !src.is_char_boundary(target) {
                    target -= 1;
                }
                self.move_to(target, cx);
            } else {
                self.move_to(0, cx);
            }
        }
    }

    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            if self.chromeless {
                cx.propagate();
                return;
            }
            self.move_to(self.content.len(), cx);
        } else {
            let cursor = self.cursor_offset().min(self.content.len());
            let src = self.content.as_ref();
            if let Some(nl_idx) = src[cursor..].find('\n').map(|i| cursor + i) {
                let line_start = src[..cursor].rfind('\n').map_or(0, |i| i + 1);
                let col = cursor - line_start;
                let next_line_start = nl_idx + 1;
                let next_line_end = src[next_line_start..]
                    .find('\n')
                    .map_or(src.len(), |i| next_line_start + i);
                let mut target = (next_line_start + col).min(next_line_end);
                while target > next_line_start && !src.is_char_boundary(target) {
                    target -= 1;
                }
                self.move_to(target, cx);
            } else {
                self.move_to(src.len(), cx);
            }
        }
    }

    pub(super) fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            self.move_to(0, cx);
        } else {
            let cursor = self.cursor_offset();
            let line_start = self.content[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0);
            self.move_to(line_start, cx);
        }
    }

    pub(super) fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            self.move_to(self.content.len(), cx);
        } else {
            let cursor = self.cursor_offset();
            let line_end = self.content[cursor..]
                .find('\n')
                .map(|i| cursor + i)
                .unwrap_or(self.content.len());
            self.move_to(line_end, cx);
        }
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        self.select_to(self.previous_boundary(cursor), cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        self.select_to(self.next_boundary(cursor), cx);
    }

    pub(super) fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = self.cursor_offset();
        self.select_to(self.previous_word_boundary(cursor), cx);
    }

    pub(super) fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = self.cursor_offset();
        self.select_to(self.next_word_boundary(cursor), cx);
    }

    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            if self.chromeless {
                cx.propagate();
                return;
            }
            self.select_to(0, cx);
        } else {
            let cursor = self.cursor_offset().min(self.content.len());
            let src = self.content.as_ref();
            if let Some(nl_idx) = src[..cursor].rfind('\n') {
                let line_before_nl = src[..nl_idx].rfind('\n').map_or(0, |i| i + 1);
                let col = cursor - (nl_idx + 1);
                let mut target = (line_before_nl + col).min(nl_idx);
                while target > line_before_nl && !src.is_char_boundary(target) {
                    target -= 1;
                }
                self.select_to(target, cx);
            } else {
                self.select_to(0, cx);
            }
        }
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            if self.chromeless {
                cx.propagate();
                return;
            }
            self.select_to(self.content.len(), cx);
        } else {
            let cursor = self.cursor_offset().min(self.content.len());
            let src = self.content.as_ref();
            if let Some(nl_idx) = src[cursor..].find('\n').map(|i| cursor + i) {
                let line_start = src[..cursor].rfind('\n').map_or(0, |i| i + 1);
                let col = cursor - line_start;
                let next_line_start = nl_idx + 1;
                let next_line_end = src[next_line_start..]
                    .find('\n')
                    .map_or(src.len(), |i| next_line_start + i);
                let mut target = (next_line_start + col).min(next_line_end);
                while target > next_line_start && !src.is_char_boundary(target) {
                    target -= 1;
                }
                self.select_to(target, cx);
            } else {
                self.select_to(src.len(), cx);
            }
        }
    }

    pub(super) fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    pub(super) fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    pub(super) fn select_all_action(
        &mut self,
        _: &SelectAll,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_all(cx);
    }
}
