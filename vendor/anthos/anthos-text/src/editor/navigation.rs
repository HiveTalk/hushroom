use std::ops::Range;

use gpui::{px, App, Context, Pixels, Point as GpuiPoint, Window};
use unicode_segmentation::UnicodeSegmentation;

use super::display_projection::shaped_col_to_buffer_col;
use super::CodeEditorState;
use crate::code_buffer::{Bias, BufferSnapshot, OffsetUtf16, Point};
use crate::input::{
    Down, End, Home, Left, Right, SelectAll, SelectDown, SelectEnd, SelectHome, SelectLeft,
    SelectRight, SelectUp, SelectWordLeft, SelectWordRight, Up, WordLeft, WordRight,
};

const BOUNDARY_WINDOW_BYTES: usize = 256;

pub fn previous_boundary_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let end = snap.clip_offset(offset.min(snap.len()), Bias::Left);
    if end == 0 {
        return 0;
    }
    let start = snap.clip_offset(end.saturating_sub(BOUNDARY_WINDOW_BYTES), Bias::Left);
    let win: String = snap.text_for_range(start..end).collect();
    win.grapheme_indices(true)
        .next_back()
        .map_or(start, |(rel, _)| start + rel)
}

pub fn next_boundary_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let len = snap.len();
    let start = snap.clip_offset(offset.min(len), Bias::Left);
    if start >= len {
        return len;
    }
    let end = snap.clip_offset((start + BOUNDARY_WINDOW_BYTES).min(len), Bias::Right);
    let win: String = snap.text_for_range(start..end).collect();
    win.grapheme_indices(true)
        .nth(1)
        .map_or(end, |(rel, _)| start + rel)
}

pub fn previous_word_boundary_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let end = snap.clip_offset(offset.min(snap.len()), Bias::Left);
    if end == 0 {
        return 0;
    }
    let start = snap.clip_offset(end.saturating_sub(BOUNDARY_WINDOW_BYTES), Bias::Left);
    let win: String = snap.text_for_range(start..end).collect();
    win.split_word_bound_indices()
        .next_back()
        .map_or(start, |(rel, _)| start + rel)
}

pub fn next_word_boundary_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let len = snap.len();
    let start = snap.clip_offset(offset.min(len), Bias::Left);
    if start >= len {
        return len;
    }
    let end = snap.clip_offset((start + BOUNDARY_WINDOW_BYTES).min(len), Bias::Right);
    let win: String = snap.text_for_range(start..end).collect();
    win.split_word_bound_indices()
        .next()
        .map_or(end, |(rel, w)| start + rel + w.len())
}

pub fn word_range_at_in(snap: &BufferSnapshot, offset: usize) -> Range<usize> {
    let len = snap.len();
    if len == 0 {
        return 0..0;
    }
    let mid = snap.clip_offset(offset.min(len), Bias::Left);
    let start = snap.clip_offset(mid.saturating_sub(BOUNDARY_WINDOW_BYTES), Bias::Left);
    let end = snap.clip_offset((mid + BOUNDARY_WINDOW_BYTES).min(len), Bias::Right);
    let win: String = snap.text_for_range(start..end).collect();
    let rel_mid = mid - start;
    for (idx, word) in win.split_word_bound_indices() {
        let word_end = idx + word.len();
        if rel_mid >= idx && (rel_mid < word_end || (rel_mid == word_end && start + word_end == len))
        {
            return (start + idx)..(start + word_end);
        }
    }
    mid..mid
}

pub fn line_range_at_in(snap: &BufferSnapshot, offset: usize) -> Range<usize> {
    let len = snap.len();
    if len == 0 {
        return 0..0;
    }
    let pt = snap.offset_to_point(snap.clip_offset(offset.min(len), Bias::Left));
    let start = snap.point_to_offset(Point::new(pt.row, 0));
    let end = if pt.row + 1 < snap.row_count() {
        snap.point_to_offset(Point::new(pt.row + 1, 0))
    } else {
        len
    };
    start..end
}

pub fn smart_home_offset_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let cur = snap.clip_offset(offset.min(snap.len()), Bias::Left);
    let pt = snap.offset_to_point(cur);
    let line_start = snap.point_to_offset(Point::new(pt.row, 0));
    let line_end = snap.point_to_offset(Point::new(pt.row, snap.line_len(pt.row)));
    let scan_end = line_end.min(line_start + BOUNDARY_WINDOW_BYTES);
    let prefix: String = snap.text_for_range(line_start..scan_end).collect();
    let ws_bytes: usize = prefix
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(char::len_utf8)
        .sum();
    let first_non_ws = line_start + ws_bytes;
    if cur == first_non_ws && first_non_ws > line_start {
        line_start
    } else {
        first_non_ws
    }
}

pub fn line_end_offset_in(snap: &BufferSnapshot, offset: usize) -> usize {
    let cur = snap.clip_offset(offset.min(snap.len()), Bias::Left);
    let pt = snap.offset_to_point(cur);
    snap.point_to_offset(Point::new(pt.row, snap.line_len(pt.row)))
}

pub fn offset_from_utf16_in(snap: &BufferSnapshot, offset_utf16: usize) -> usize {
    let max_u16 = snap.max_point_utf16();
    let total_u16 = snap.point_utf16_to_offset_utf16(max_u16);
    snap.offset_utf16_to_offset(OffsetUtf16(offset_utf16.min(total_u16.0)))
}

pub fn offset_to_utf16_in(snap: &BufferSnapshot, byte_offset: usize) -> usize {
    let clamped = snap.clip_offset(byte_offset.min(snap.len()), Bias::Left);
    snap.offset_to_offset_utf16(clamped).0
}

impl CodeEditorState {
    pub(super) fn range_to_utf16(&self, range: &Range<usize>, cx: &App) -> Range<usize> {
        let snap = self.buffer.read(cx).snapshot();
        offset_to_utf16_in(&snap, range.start)..offset_to_utf16_in(&snap, range.end)
    }

    pub(super) fn range_from_utf16(&self, range_utf16: &Range<usize>, cx: &App) -> Range<usize> {
        let snap = self.buffer.read(cx).snapshot();
        offset_from_utf16_in(&snap, range_utf16.start)..offset_from_utf16_in(&snap, range_utf16.end)
    }

    pub(super) fn select_word_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let range = word_range_at_in(&self.buffer.read(cx).snapshot(), offset);
        self.selected_range = range.clone();
        self.selection_reversed = false;
        self.selection_anchor = Some(range);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub(super) fn select_line_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let range = line_range_at_in(&self.buffer.read(cx).snapshot(), offset);
        self.selected_range = range.clone();
        self.selection_reversed = false;
        self.selection_anchor = Some(range);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub(super) fn index_for_mouse_position(&self, position: GpuiPoint<Pixels>, cx: &App) -> usize {
        let snap = self.buffer.read(cx).snapshot();
        if snap.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        let lh = f32::from(self.last_line_height).max(1.0);
        let rel_y = f32::from(position.y - bounds.top());
        let max_display_row = snap
            .row_count()
            .saturating_sub(self.display_map.fold_map.hidden_row_count())
            .saturating_sub(1);
        let target_display_row = if rel_y <= 0.0 {
            0
        } else {
            (rel_y / lh).floor() as u32
        }
        .min(max_display_row);

        let local_x = (position.x - bounds.left() + self.scroll_x).max(px(0.0));
        if let Some(vl) = self
            .last_visible_lines
            .iter()
            .find(|vl| vl.display_row == target_display_row)
        {
            let shaped_idx = vl.shaped.closest_index_for_x(local_x);
            let raw_len = vl.seg_end.saturating_sub(vl.seg_start);
            let buf_col = shaped_col_to_buffer_col(shaped_idx, raw_len, &vl.inlays) as usize;
            return snap.clip_offset((vl.seg_start + buf_col).min(vl.seg_end), Bias::Left);
        }
        let buf_row = self
            .display_map
            .fold_map
            .to_buffer_row(target_display_row)
            .min(snap.row_count().saturating_sub(1));
        snap.point_to_offset(Point::new(buf_row, 0))
    }

    pub(super) fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = previous_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
            self.move_to(prev, cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = next_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
            self.move_to(next, cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let prev =
            previous_word_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.move_to(prev, cx);
    }

    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        let next = next_word_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.move_to(next, cx);
    }

    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        let target = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let cur_disp = self.display_map.fold_map.to_fold_row(pt.row);
            if cur_disp == 0 {
                0
            } else {
                let prev_buf_row = self
                    .display_map
                    .fold_map
                    .to_buffer_row(cur_disp - 1)
                    .min(snap.row_count().saturating_sub(1));
                snap.point_to_offset(snap.clip_point(Point::new(prev_buf_row, pt.column), Bias::Left))
            }
        };
        self.move_to(target, cx);
    }

    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        let target = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let cur_disp = self.display_map.fold_map.to_fold_row(pt.row);
            let total_disp = snap
                .row_count()
                .saturating_sub(self.display_map.fold_map.hidden_row_count());
            if cur_disp + 1 >= total_disp {
                snap.len()
            } else {
                let next_buf_row = self
                    .display_map
                    .fold_map
                    .to_buffer_row(cur_disp + 1)
                    .min(snap.row_count().saturating_sub(1));
                snap.point_to_offset(snap.clip_point(Point::new(next_buf_row, pt.column), Bias::Left))
            }
        };
        self.move_to(target, cx);
    }

    pub(super) fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let target = smart_home_offset_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.move_to(target, cx);
    }

    pub(super) fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let target = line_end_offset_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.move_to(target, cx);
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let prev = previous_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(prev, cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let next = next_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(next, cx);
    }

    pub(super) fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev =
            previous_word_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(prev, cx);
    }

    pub(super) fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = next_word_boundary_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(next, cx);
    }

    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let target = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let cur_disp = self.display_map.fold_map.to_fold_row(pt.row);
            if cur_disp == 0 {
                0
            } else {
                let prev_buf_row = self
                    .display_map
                    .fold_map
                    .to_buffer_row(cur_disp - 1)
                    .min(snap.row_count().saturating_sub(1));
                snap.point_to_offset(snap.clip_point(Point::new(prev_buf_row, pt.column), Bias::Left))
            }
        };
        self.select_to(target, cx);
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let target = {
            let snap = self.buffer.read(cx).snapshot();
            let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
            let pt = snap.offset_to_point(cur);
            let cur_disp = self.display_map.fold_map.to_fold_row(pt.row);
            let total_disp = snap
                .row_count()
                .saturating_sub(self.display_map.fold_map.hidden_row_count());
            if cur_disp + 1 >= total_disp {
                snap.len()
            } else {
                let next_buf_row = self
                    .display_map
                    .fold_map
                    .to_buffer_row(cur_disp + 1)
                    .min(snap.row_count().saturating_sub(1));
                snap.point_to_offset(snap.clip_point(Point::new(next_buf_row, pt.column), Bias::Left))
            }
        };
        self.select_to(target, cx);
    }

    pub(super) fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        let target = smart_home_offset_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(target, cx);
    }

    pub(super) fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        let target = line_end_offset_in(&self.buffer.read(cx).snapshot(), self.cursor_offset());
        self.select_to(target, cx);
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
