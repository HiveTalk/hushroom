use std::ops::Range;

use gpui::{
    point, Bounds, Context, EntityInputHandler, Pixels, Point as GpuiPoint, UTF16Selection, Window,
};

use super::display_projection::buffer_col_to_shaped_col;
use super::navigation::{offset_from_utf16_in, offset_to_utf16_in};
use super::CodeEditorState;
use crate::code_buffer::{Bias, LineEnding};

impl EntityInputHandler for CodeEditorState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let snap = self.buffer.read(cx).snapshot();
        let start = offset_from_utf16_in(&snap, range_utf16.start);
        let end = offset_from_utf16_in(&snap, range_utf16.end).max(start);
        actual_range.replace(offset_to_utf16_in(&snap, start)..offset_to_utf16_in(&snap, end));
        Some(snap.text_for_range(start..end).collect())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.clamp_selection_to_buffer(cx);
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range, cx),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range, cx))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only
            || (self.vim_enabled && self.vim_state.mode != anthos_buffer::VimMode::Insert)
        {
            return;
        }
        self.clamp_selection_to_buffer(cx);

        let mut normalized = new_text.to_string();
        LineEnding::normalize(&mut normalized);
        if range_utf16.is_none() && self.marked_range.is_none() && self.has_multiple_cursors() {
            self.apply_multi_insert(&normalized, window, cx);
            return;
        }

        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r, cx))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let (start, end) = {
            let snap = self.buffer.read(cx).snapshot();
            let s = snap.clip_offset(range.start.min(snap.len()), Bias::Left);
            let e = snap.clip_offset(range.end.min(snap.len()), Bias::Left).max(s);
            (s, e)
        };

        let inserted_len = normalized.len();
        self.buffer.update(cx, |buf, cx| {
            buf.edit_interactive([(start..end, normalized)]);
            cx.notify();
        });

        let new_offset = start + inserted_len;
        let row = self.buffer.read(cx).snapshot().offset_to_point(new_offset).row;
        self.selected_range = new_offset..new_offset;
        self.selection_reversed = false;
        self.marked_range = None;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only
            || (self.vim_enabled && self.vim_state.mode != anthos_buffer::VimMode::Insert)
        {
            return;
        }
        self.clamp_selection_to_buffer(cx);

        let mut normalized = new_text.to_string();
        LineEnding::normalize(&mut normalized);
        if range_utf16.is_none() && self.marked_range.is_none() && self.has_multiple_cursors() {
            self.apply_multi_insert(&normalized, window, cx);
            return;
        }

        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r, cx))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let (start, end) = {
            let snap = self.buffer.read(cx).snapshot();
            let s = snap.clip_offset(range.start.min(snap.len()), Bias::Left);
            let e = snap.clip_offset(range.end.min(snap.len()), Bias::Left).max(s);
            (s, e)
        };

        let inserted_len = normalized.len();
        self.buffer.update(cx, |buf, cx| {
            buf.edit_interactive([(start..end, normalized.clone())]);
            cx.notify();
        });

        self.marked_range = (!normalized.is_empty()).then_some(start..start + inserted_len);
        self.selected_range = if let Some(rel_u16) = new_selected_range_utf16 {
            let snap = self.buffer.read(cx).snapshot();
            let base_u16 = offset_to_utf16_in(&snap, start);
            let s = offset_from_utf16_in(&snap, base_u16 + rel_u16.start);
            let e = offset_from_utf16_in(&snap, base_u16 + rel_u16.end).max(s);
            s..e
        } else {
            (start + inserted_len)..(start + inserted_len)
        };

        let row = self
            .buffer
            .read(cx)
            .snapshot()
            .offset_to_point(self.cursor_offset())
            .row;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16, cx);
        let vl = self
            .last_visible_lines
            .iter()
            .find(|vl| range.start >= vl.seg_start && range.start <= vl.seg_end)?;
        let raw_len = vl.seg_end.saturating_sub(vl.seg_start);
        let sh0 = buffer_col_to_shaped_col(
            range.start.saturating_sub(vl.seg_start) as u32,
            raw_len,
            &vl.inlays,
        );
        let sh1 = buffer_col_to_shaped_col(
            range.end.min(vl.seg_end).saturating_sub(vl.seg_start) as u32,
            raw_len,
            &vl.inlays,
        );
        let row_top = bounds.top() + self.last_line_height * (vl.display_row as f32);
        let x0 = bounds.left() - self.scroll_x + vl.shaped.x_for_index(sh0);
        let x1 = bounds.left() - self.scroll_x + vl.shaped.x_for_index(sh1);
        Some(Bounds::from_corners(
            point(x0, row_top),
            point(x1, row_top + self.last_line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point_px: GpuiPoint<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte_idx = self.index_for_mouse_position(point_px, cx);
        let snap = self.buffer.read(cx).snapshot();
        Some(offset_to_utf16_in(&snap, byte_idx))
    }
}
