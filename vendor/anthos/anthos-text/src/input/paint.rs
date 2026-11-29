use anthos_core::ActiveTheme;
use gpui::{
    fill, point, px, size, App, Bounds, DispatchPhase, ElementInputHandler, Entity, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, TextRun, Window,
};

use super::element::TextPrepaintState;
use super::shaping::{shape_code_lines, shape_multiline_segments};
use super::state::InputState;

#[allow(clippy::too_many_arguments)]
pub(super) fn prepaint_multiline(
    input_ent: &Entity<InputState>,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    line_height: Pixels,
    custom_runs: Option<&[Vec<TextRun>]>,
    is_focused: bool,
    window: &Window,
    cx: &mut App,
) -> TextPrepaintState {
    let theme = cx.theme().clone();
    let style = window.text_style();
    let (
        content,
        selected_range,
        placeholder,
        masked,
        cursor_visible,
        is_code_mode,
        cursor_disp,
        sel_start_disp,
        sel_end_disp,
        old_visual_row_count,
    ) = {
        let input = input_ent.read(cx);
        let is_placeholder = input.content.is_empty();
        let cursor_offset = input.cursor_offset();
        let cursor_disp = if is_placeholder {
            0
        } else {
            input.to_display_offset(cursor_offset)
        };
        let sel_start_disp = input.to_display_offset(input.selected_range.start);
        let sel_end_disp = input.to_display_offset(input.selected_range.end);
        (
            input.content.clone(),
            input.selected_range.clone(),
            input.placeholder.clone(),
            input.masked,
            input.cursor_visible,
            input.code_mode,
            cursor_disp,
            sel_start_disp,
            sel_end_disp,
            input.visual_row_count,
        )
    };

    let (display_text, text_color) = if content.is_empty() {
        (placeholder, theme.muted_foreground)
    } else if masked {
        (
            "•".repeat(content.chars().count()).into(),
            theme.foreground,
        )
    } else {
        (content.clone(), theme.foreground)
    };

    let usable_width = bounds.size.width.max(px(1.0));
    let is_placeholder = content.is_empty();
    let segments = if is_code_mode && !is_placeholder {
        shape_code_lines(
            &display_text,
            font_size,
            style.font(),
            text_color,
            custom_runs,
            window,
        )
    } else {
        shape_multiline_segments(
            &display_text,
            font_size,
            style.font(),
            text_color,
            usable_width,
            window,
        )
    };

    let mut selections = Vec::new();
    let mut active_line_quad = None;
    let mut cursor_quad = None;

    for (row_idx, (seg_start, seg_end, shaped)) in segments.iter().enumerate() {
        let row_top = bounds.top() + line_height * (row_idx as f32);
        if !is_placeholder && !selected_range.is_empty() {
            let s0 = sel_start_disp.max(*seg_start);
            let s1 = sel_end_disp.min(*seg_end);
            if s1 > s0 {
                let x0 = shaped.x_for_index(s0 - *seg_start);
                let x1 = shaped.x_for_index(s1 - *seg_start);
                selections.push(fill(
                    Bounds::from_corners(
                        point(bounds.left() + x0, row_top),
                        point(bounds.left() + x1.max(x0 + px(4.0)), row_top + line_height),
                    ),
                    theme.ring.opacity(0.30),
                ));
            }
        }

        let is_last_row = row_idx + 1 == segments.len();
        let on_this_row = if is_placeholder {
            row_idx == 0
        } else if cursor_disp >= *seg_start && cursor_disp < *seg_end {
            true
        } else if cursor_disp == *seg_end {
            is_last_row || display_text.as_bytes().get(*seg_end) == Some(&b'\n')
        } else {
            false
        };

        if is_focused && is_code_mode && on_this_row && active_line_quad.is_none() {
            active_line_quad = Some(fill(
                Bounds::new(
                    point(bounds.left(), row_top),
                    size(bounds.size.width, line_height),
                ),
                theme.accent.opacity(0.30),
            ));
        }

        if is_focused && cursor_visible && on_this_row && cursor_quad.is_none() {
            let local_off = cursor_disp.saturating_sub(*seg_start).min(seg_end - seg_start);
            let cx_px = if is_placeholder {
                px(0.0)
            } else {
                shaped.x_for_index(local_off)
            };
            cursor_quad = Some(fill(
                Bounds::new(
                    point(bounds.left() + cx_px, row_top),
                    size(px(1.5), line_height),
                ),
                theme.foreground,
            ));
        }
    }

    let new_visual_rows = if is_placeholder { 1 } else { segments.len() };
    if old_visual_row_count != new_visual_rows {
        input_ent.update(cx, |s, cx| {
            s.visual_row_count = new_visual_rows;
            cx.notify();
        });
    }

    TextPrepaintState {
        line: None,
        multiline_lines: segments,
        active_line: active_line_quad,
        cursor: cursor_quad,
        selections,
    }
}

pub(super) fn paint_text_canvas(
    input_ent: &Entity<InputState>,
    bounds: Bounds<Pixels>,
    prepaint: &mut TextPrepaintState,
    window: &mut Window,
    cx: &mut App,
) {
    let focus_handle = input_ent.read(cx).focus_handle.clone();
    let scroll_x = input_ent.read(cx).scroll_x;
    let is_selecting = input_ent.read(cx).is_selecting;
    let is_multiline = input_ent.read(cx).multiline;

    window.handle_input(
        &focus_handle,
        ElementInputHandler::new(bounds, input_ent.clone()),
        cx,
    );

    // Window-level mouse capture for drag-selection outside the element hitbox
    if is_selecting {
        let input_move = input_ent.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                input_move.update(cx, |input, cx| {
                    if input.is_selecting {
                        // Autoscroll horizontally when dragging outside bounds
                        if !input.multiline
                            && let Some(b) = input.last_bounds
                        {
                            if event.position.x < b.left() {
                                let delta = b.left() - event.position.x;
                                input.scroll_x = (input.scroll_x - delta * 0.1).max(px(0.0));
                            } else if event.position.x > b.right() {
                                let delta = event.position.x - b.right();
                                input.scroll_x += delta * 0.1;
                            }
                        }
                        input.on_mouse_move(event, window, cx);
                    }
                });
            }
        });

        let input_up = input_ent.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, _phase, window, cx| {
            if event.button == MouseButton::Left {
                input_up.update(cx, |input, cx| {
                    input.on_mouse_up(event, window, cx);
                });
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

        if is_multiline {
            let segments = std::mem::take(&mut prepaint.multiline_lines);
            for (row_idx, (_, _, shaped)) in segments.iter().enumerate() {
                let origin = point(
                    bounds.origin.x,
                    bounds.origin.y + line_height * (row_idx as f32),
                );
                let _ = shaped.paint(
                    origin,
                    line_height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            input_ent.update(cx, |input, _| {
                input.last_lines = segments;
                input.last_line_height = line_height;
                input.last_bounds = Some(bounds);
            });
        } else if let Some(line) = prepaint.line.take() {
            let y_offset = if bounds.size.height > line_height {
                (bounds.size.height - line_height) / 2.0
            } else {
                px(0.0)
            };
            let origin = point(bounds.origin.x - scroll_x, bounds.origin.y + y_offset);
            let _ = line.paint(
                origin,
                line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            input_ent.update(cx, |input, _| {
                input.last_layout = Some(line);
                input.last_bounds = Some(bounds);
            });
        }
        if let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
    });
}
