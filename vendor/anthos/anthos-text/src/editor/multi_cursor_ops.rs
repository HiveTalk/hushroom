//! Multi-Cursor, `DisplayMap` Fold/Inlay Sync, & Extra-Caret Painting for [`CodeEditorState`].

use anthos_buffer::{BufferSnapshot, SelectionsCollection};
use anthos_core::Theme;
use gpui::{fill, point, px, size, App, Bounds, Context, PaintQuad, Pixels, Window};

use super::display_projection::{buffer_col_to_shaped_col, VisibleDisplayLine};
use super::CodeEditorState;

impl CodeEditorState {
    pub fn has_multiple_cursors(&self) -> bool {
        self.multi_selections.count() > 1
    }

    pub fn cursor_count(&self) -> usize {
        self.multi_selections.count().max(1)
    }

    pub fn clear_extra_cursors(&mut self, cx: &mut Context<Self>) {
        if self.multi_selections.count() > 0 {
            self.multi_selections = SelectionsCollection::new();
            cx.notify();
        }
    }

    /// `Ctrl+D`: expands word at cursor or adds next exact occurrence as an active caret.
    pub fn select_next_occurrence_ctrl_d(&mut self, cx: &mut Context<Self>) -> usize {
        let primary = self.selected_range.clone();
        let rev = self.selection_reversed;
        let (count, latest_range) = self.buffer.update(cx, |buf, _| {
            if self.multi_selections.count() == 0 {
                self.multi_selections.set_single(buf, primary.clone(), rev);
            }
            let _ = self.multi_selections.select_next_occurrence(buf);
            let snap = buf.snapshot();
            let resolved = self.multi_selections.resolved_ranges(&snap);
            let last = resolved.last().cloned().unwrap_or(primary);
            (self.multi_selections.count().max(1), last)
        });
        let row = self
            .buffer
            .read(cx)
            .snapshot()
            .offset_to_point(latest_range.start)
            .row;
        self.selected_range = latest_range;
        self.selection_reversed = false;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
        count
    }

    /// `Alt+Click`: toggles an independent caret at `offset`.
    pub fn toggle_alt_cursor(&mut self, offset: usize, cx: &mut Context<Self>) {
        let primary = self.selected_range.clone();
        let rev = self.selection_reversed;
        let latest_range = self.buffer.update(cx, |buf, _| {
            if self.multi_selections.count() == 0 {
                self.multi_selections.set_single(buf, primary.clone(), rev);
            }
            self.multi_selections.toggle_cursor_at_offset(buf, offset);
            let snap = buf.snapshot();
            self.multi_selections
                .resolved_ranges(&snap)
                .last()
                .cloned()
                .unwrap_or(offset..offset)
        });
        let row = self
            .buffer
            .read(cx)
            .snapshot()
            .offset_to_point(latest_range.start)
            .row;
        self.selected_range = latest_range;
        self.selection_reversed = false;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
    }

    /// Toggles a `DisplayMap` fold starting at `start_row..=end_row`.
    pub fn toggle_fold_range(&mut self, start_row: u32, end_row: u32, cx: &mut Context<Self>) -> bool {
        let folded = self.display_map.fold_map.toggle_fold(start_row, end_row);
        cx.notify();
        folded
    }

    pub(super) fn apply_multi_insert(
        &mut self,
        inserted: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let carets = self.buffer.update(cx, |buf, cx| {
            let next = self.multi_selections.apply_insert_all(buf, inserted);
            cx.notify();
            next
        });
        self.finish_multi_edit(carets, window, cx);
    }

    pub(super) fn apply_multi_backspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let carets = self.buffer.update(cx, |buf, cx| {
            let next = self.multi_selections.apply_backspace_all(buf);
            cx.notify();
            next
        });
        self.finish_multi_edit(carets, window, cx);
    }

    pub(super) fn apply_multi_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let carets = self.buffer.update(cx, |buf, cx| {
            let next = self.multi_selections.apply_delete_all(buf);
            cx.notify();
            next
        });
        self.finish_multi_edit(carets, window, cx);
    }

    fn finish_multi_edit(
        &mut self,
        carets: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&last_caret) = carets.last() {
            let row = self
                .buffer
                .read(cx)
                .snapshot()
                .offset_to_point(last_caret)
                .row;
            self.selected_range = last_caret..last_caret;
            self.selection_reversed = false;
            self.marked_range = None;
            self.pending_reveal_row = Some(row);
        }
        self.pause_blinking(cx);
        cx.notify();
        self.trigger_change(window, cx);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn append_multi_cursor_quads(
    editor: &gpui::Entity<CodeEditorState>,
    snap: &BufferSnapshot,
    visible_lines: &[VisibleDisplayLine],
    bounds: &Bounds<Pixels>,
    scroll_x: Pixels,
    line_height: Pixels,
    is_focused: bool,
    cursor_visible: bool,
    theme: &Theme,
    selections_out: &mut Vec<PaintQuad>,
    cursors_out: &mut Vec<PaintQuad>,
    cx: &App,
) {
    let ed = editor.read(cx);
    if ed.multi_selections.count() <= 1 {
        return;
    }
    let ranges = ed.multi_selections.resolved_ranges(snap);
    for r in ranges {
        let caret_off = r.end;
        let caret_row = snap.offset_to_point(caret_off.min(snap.len())).row;
        for vl in visible_lines {
            let row_top = bounds.top() + line_height * (vl.display_row as f32);
            let raw_len = vl.seg_end.saturating_sub(vl.seg_start);
            if !r.is_empty() {
                let s0 = r.start.max(vl.seg_start);
                let s1 = r.end.min(vl.seg_end);
                if s1 > s0 {
                    let sh0 = buffer_col_to_shaped_col(
                        s0.saturating_sub(vl.seg_start) as u32,
                        raw_len,
                        &vl.inlays,
                    );
                    let sh1 = buffer_col_to_shaped_col(
                        s1.saturating_sub(vl.seg_start).min(raw_len) as u32,
                        raw_len,
                        &vl.inlays,
                    );
                    let x0 = vl.shaped.x_for_index(sh0);
                    let x1 = vl.shaped.x_for_index(sh1);
                    selections_out.push(fill(
                        Bounds::from_corners(
                            point(bounds.left() - scroll_x + x0, row_top),
                            point(
                                bounds.left() - scroll_x + x1.max(x0 + px(4.0)),
                                row_top + line_height,
                            ),
                        ),
                        theme.ring.opacity(0.28),
                    ));
                }
            }
            if is_focused && cursor_visible && vl.buffer_row == caret_row {
                let local_off = caret_off.saturating_sub(vl.seg_start).min(raw_len);
                let sh_cur = buffer_col_to_shaped_col(local_off as u32, raw_len, &vl.inlays);
                let cx_px = vl.shaped.x_for_index(sh_cur);
                cursors_out.push(fill(
                    Bounds::new(
                        point(bounds.left() - scroll_x + cx_px, row_top),
                        size(px(1.5), line_height),
                    ),
                    theme.chart[1],
                ));
            }
        }
    }
}
