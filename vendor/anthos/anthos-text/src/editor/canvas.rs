use anthos_core::ActiveTheme;
use gpui::{
    point, px, relative, App, Bounds, DispatchPhase, Element, ElementId, ElementInputHandler,
    Entity, GlobalElementId, InspectorElementId, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, Style, TextRun, Window,
};

use super::display_projection::{
    append_primary_selection_and_cursor_quads, buffer_col_to_shaped_col, splice_inlays_into_runs,
    VisibleDisplayLine,
};
use super::multi_cursor_ops::append_multi_cursor_quads;
use super::wrap_layout::project_wrapped_or_block_lines;
use super::CodeEditorState;
use crate::code_buffer::{Bias, Point};

const OVERSCAN_ROWS: u32 = 16;
const SYNTAX_LOOKBACK_ROWS: u32 = 24;

pub(super) struct CodeEditorCanvas {
    pub(super) editor: Entity<CodeEditorState>,
}

pub(super) struct CodeEditorPrepaint {
    visible_lines: Vec<VisibleDisplayLine>,
    active_line: Option<gpui::PaintQuad>,
    cursors: Vec<gpui::PaintQuad>,
    selections: Vec<gpui::PaintQuad>,
}

impl Element for CodeEditorCanvas {
    type RequestLayoutState = ();
    type PrepaintState = CodeEditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let (display_rows, min_rows) = {
            let ed = self.editor.read(cx);
            (ed.total_visual_rows(cx), ed.min_rows.max(1))
        };
        let lh = window.line_height();
        style.size.height = (lh * (display_rows.max(min_rows) as f32)).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.theme().clone();
        let text_style = window.text_style();
        let font = text_style.font();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let lh_f = f32::from(line_height).max(1.0);

        let is_focused = self.editor.read(cx).focus_handle.is_focused(window);
        if self.editor.read(cx).is_focused_last_frame != is_focused {
            self.editor.update(cx, |ed, cx| {
                ed.is_focused_last_frame = is_focused;
                if is_focused {
                    ed.pause_blinking(cx);
                } else {
                    ed.blink_epoch += 1;
                    ed.blinking_paused = false;
                    ed.cursor_visible = true;
                }
            });
        }

        let (
            snap,
            selected_range,
            cursor_offset,
            cursor_visible,
            block_cursor,
            mut scroll_x,
            highlighter,
            slice_hl,
            diag_rev,
            display_map,
        ) = {
            let ed = self.editor.read(cx);
            let snap = ed.buffer.read(cx).snapshot();
            let len = snap.len();
            let s = snap.clip_offset(ed.selected_range.start.min(len), Bias::Left);
            let e = snap
                .clip_offset(ed.selected_range.end.min(len), Bias::Left)
                .max(s);
            let cur = if ed.selection_reversed { s } else { e };
            (
                snap,
                s..e,
                cur,
                ed.cursor_visible,
                ed.vim_enabled && ed.vim_state.mode != anthos_buffer::VimMode::Insert,
                ed.scroll_x,
                ed.highlighter.clone(),
                ed.slice_highlighter.clone(),
                ed.diagnostic_revision,
                ed.display_map.clone(),
            )
        };
        let fold_map = &display_map.fold_map;
        let inlay_map = &display_map.inlay_map;
        let has_wrap_or_blocks =
            display_map.wrap_map.wrap_width_cols.is_some() || !display_map.blocks().is_empty();
        if display_map.wrap_map.wrap_width_cols.is_some() {
            scroll_x = px(0.0);
        }

        let total_rows = snap.row_count().max(1);
        let total_display_rows = if has_wrap_or_blocks {
            display_map.snapshot(&snap).display_row_count().max(1)
        } else {
            total_rows.saturating_sub(fold_map.hidden_row_count()).max(1)
        };
        let top_above_window = (-f32::from(bounds.origin.y)).max(0.0);
        let win_h = f32::from(window.viewport_size().height).max(300.0);
        let bottom_in_canvas = (win_h - f32::from(bounds.origin.y)).max(0.0);

        let raw_first = (top_above_window / lh_f).floor() as u32;
        let first_display_row = raw_first
            .saturating_sub(OVERSCAN_ROWS)
            .min(total_display_rows.saturating_sub(1));
        let raw_end = ((bottom_in_canvas) / lh_f).ceil() as u32;
        let end_display_row = (raw_end + OVERSCAN_ROWS)
            .min(total_display_rows)
            .max(first_display_row + 1);

        let cursor_pt = snap.offset_to_point(cursor_offset);
        let visible_lines = if has_wrap_or_blocks {
            project_wrapped_or_block_lines(
                &snap,
                &display_map,
                first_display_row,
                end_display_row,
                slice_hl.as_ref(),
                &font,
                font_size,
                &theme,
                window,
                cx,
            )
        } else {
            let first_buf_row = fold_map
                .to_buffer_row(first_display_row)
                .min(total_rows.saturating_sub(1));
            let end_buf_row = (fold_map.to_buffer_row(end_display_row - 1) + 1)
                .min(total_rows)
                .max(first_buf_row + 1);

            let ctx_start_row = first_buf_row.saturating_sub(SYNTAX_LOOKBACK_ROWS);
            let slice_start = snap.point_to_offset(Point::new(ctx_start_row, 0));
            let slice_end = snap.point_to_offset(Point::new(
                end_buf_row - 1,
                snap.line_len(end_buf_row - 1),
            ));
            let slice_text: String = snap.text_for_range(slice_start..slice_end).collect();
            let syntax_runs = super::wrap_layout::resolve_cached_slice_runs(
                &self.editor, &snap, diag_rev, ctx_start_row, end_buf_row, &slice_text,
                slice_hl.as_ref(), highlighter.as_ref(), &font, font_size, &theme, cx,
            );

            let slice_lines: Vec<&str> = slice_text.split('\n').collect();
            let usable_w = bounds.size.width.max(px(40.0));
            let inlay_fg = theme.muted_foreground;
            let inlay_bg = theme.muted.opacity(0.45);
            let ghost_fg = theme.muted_foreground.opacity(0.65);
            let mut lines =
                Vec::with_capacity((end_display_row - first_display_row) as usize);

            for display_row in first_display_row..end_display_row {
                let buffer_row = fold_map.to_buffer_row(display_row).min(total_rows - 1);
                let rel_idx = (buffer_row - ctx_start_row) as usize;
            let raw_line = slice_lines.get(rel_idx).copied().unwrap_or("");
            let seg_start = snap.point_to_offset(Point::new(buffer_row, 0));
            let seg_end = seg_start + raw_line.len();

            let inlays = inlay_map.inlays_for_row(buffer_row).to_vec();
            let fold_hidden_lines = fold_map
                .fold_at_header(buffer_row)
                .map(|f| f.end_row.saturating_sub(f.start_row));
            let fold_badge = fold_hidden_lines.map(|n| format!(" \u{22EF} {n} lines"));
            let base_runs: &[TextRun] = syntax_runs
                .as_ref()
                .and_then(|all| all.get(rel_idx))
                .map(Vec::as_slice)
                .unwrap_or(&[]);

            let (proj_text, proj_runs) = splice_inlays_into_runs(
                raw_line,
                base_runs,
                &inlays,
                fold_badge.as_deref(),
                &font,
                theme.foreground,
                inlay_fg,
                inlay_bg,
                ghost_fg,
            );
            let shaped = window.text_system().shape_line(
                SharedString::from(proj_text),
                font_size,
                &proj_runs,
                None,
            );

            if display_map.wrap_map.wrap_width_cols.is_none() && buffer_row == cursor_pt.row {
                let local_cur = cursor_offset
                    .saturating_sub(seg_start)
                    .min(seg_end - seg_start);
                let sh_cur = buffer_col_to_shaped_col(local_cur as u32, raw_line.len(), &inlays);
                let cur_x = shaped.x_for_index(sh_cur);
                if cur_x - scroll_x > usable_w - px(12.0) {
                    scroll_x = cur_x - usable_w + px(24.0);
                } else if cur_x - scroll_x < px(4.0) {
                    scroll_x = (cur_x - px(12.0)).max(px(0.0));
                }
            }
            lines.push(VisibleDisplayLine {
                display_row,
                buffer_row,
                seg_start,
                seg_end,
                is_wrapped_continuation: false,
                is_custom_block: false,
                fold_hidden_lines,
                inlays,
                shaped,
            });
        }
        lines
        };

        if self.editor.read(cx).scroll_x != scroll_x {
            self.editor.update(cx, |ed, _| ed.scroll_x = scroll_x);
        }

        let mut selections = Vec::new();
        let mut cursors = Vec::new();
        let active_line = append_primary_selection_and_cursor_quads(
            &visible_lines, &selected_range, cursor_offset, cursor_pt.row, &bounds, scroll_x,
            line_height, is_focused, cursor_visible, block_cursor, &theme, &mut selections, &mut cursors,
        );
        append_multi_cursor_quads(
            &self.editor, &snap, &visible_lines, &bounds, scroll_x, line_height,
            is_focused, cursor_visible, &theme, &mut selections, &mut cursors, cx,
        );

        CodeEditorPrepaint {
            visible_lines,
            active_line,
            cursors,
            selections,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, scroll_x, is_selecting) = {
            let ed = self.editor.read(cx);
            (ed.focus_handle.clone(), ed.scroll_x, ed.is_selecting)
        };

        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        if is_selecting {
            let ed_move = self.editor.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    ed_move.update(cx, |ed, cx| {
                        if ed.is_selecting {
                            ed.on_mouse_move(event, window, cx);
                        }
                    });
                }
            });
            let ed_up = self.editor.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, _phase, window, cx| {
                if event.button == MouseButton::Left {
                    ed_up.update(cx, |ed, cx| ed.on_mouse_up(event, window, cx));
                }
            });
        }

        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            let line_height = window.line_height();
            if let Some(act) = prepaint.active_line.take() {
                window.paint_quad(act);
            }
            for sel in prepaint.selections.drain(..) {
                window.paint_quad(sel);
            }
            let lines = std::mem::take(&mut prepaint.visible_lines);
            for vl in &lines {
                let origin = point(
                    bounds.origin.x - scroll_x,
                    bounds.origin.y + line_height * (vl.display_row as f32),
                );
                let _ = vl.shaped.paint(
                    origin,
                    line_height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            self.editor.update(cx, |ed, _| {
                ed.last_visible_lines = lines;
                ed.last_line_height = line_height;
                ed.last_bounds = Some(bounds);
            });
            for cur in prepaint.cursors.drain(..) {
                window.paint_quad(cur);
            }
        });
    }
}
