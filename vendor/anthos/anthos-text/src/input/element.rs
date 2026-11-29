use std::sync::Arc;

use anthos_core::ActiveTheme;
use gpui::{
    fill, point, px, relative, size, App, Bounds, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, Pixels, ShapedLine, Style, TextRun, UnderlineStyle, Window,
};

use super::paint::{paint_text_canvas, prepaint_multiline};
use super::state::InputState;

pub struct TextCanvasElement {
    pub input: Entity<InputState>,
}

pub struct TextPrepaintState {
    pub line: Option<ShapedLine>,
    pub multiline_lines: Vec<(usize, usize, ShapedLine)>,
    pub active_line: Option<gpui::PaintQuad>,
    pub cursor: Option<gpui::PaintQuad>,
    pub selections: Vec<gpui::PaintQuad>,
}

impl Element for TextCanvasElement {
    type RequestLayoutState = ();
    type PrepaintState = TextPrepaintState;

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
        let (is_multiline, is_chromeless, min_rows, visual_rows, newline_rows) = {
            let s = self.input.read(cx);
            (
                s.multiline,
                s.chromeless,
                s.min_rows as usize,
                s.visual_row_count,
                s.content.split('\n').count(),
            )
        };
        if is_multiline {
            let rows = visual_rows.max(newline_rows).max(min_rows.max(1));
            let lh = window.line_height();
            style.size.height = (lh * (rows as f32)).into();
        } else if is_chromeless {
            style.size.height = window.line_height().into();
        } else {
            style.size.height = relative(1.0).into();
        }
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
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();

        let is_focused_now = self.input.read(cx).focus_handle.is_focused(window);
        if self.input.read(cx).is_focused_last_frame != is_focused_now {
            self.input.update(cx, |s, cx| {
                s.is_focused_last_frame = is_focused_now;
                if is_focused_now {
                    s.pause_blinking(cx);
                } else {
                    s.blink_epoch += 1;
                    s.blinking_paused = false;
                    s.cursor_visible = true;
                }
            });
        }

        let cached_runs: Option<Arc<Vec<Vec<TextRun>>>> = {
            let s = self.input.read(cx);
            if s.multiline && s.code_mode && !s.content.is_empty() {
                if let Some((ref c_txt, c_sz, c_dark, ref runs)) = s.cached_code_runs
                    && c_txt == &s.content
                    && c_sz == font_size
                    && c_dark == theme.is_dark
                {
                    Some(runs.clone())
                } else if let Some(hl) = s.highlighter.clone() {
                    let txt = s.content.clone();
                    let computed = Arc::new(hl(&txt, style.font(), theme.foreground, cx));
                    let ret = computed.clone();
                    self.input.update(cx, |st, _| {
                        st.cached_code_runs = Some((txt, font_size, theme.is_dark, computed));
                    });
                    Some(ret)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if self.input.read(cx).multiline {
            return prepaint_multiline(
                &self.input,
                bounds,
                font_size,
                line_height,
                cached_runs.as_deref().map(Vec::as_slice),
                is_focused_now,
                window,
                cx,
            );
        }

        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor_offset = input.cursor_offset();
        let placeholder = input.placeholder.clone();
        let masked = input.masked;
        let marked_range = input.marked_range.clone();
        let cursor_visible = input.cursor_visible;
        let is_focused = is_focused_now;

        let (display_text, text_color) = if content.is_empty() {
            (placeholder.clone(), theme.muted_foreground)
        } else if masked {
            (
                "•".repeat(content.chars().count()).into(),
                theme.foreground,
            )
        } else {
            (content.clone(), theme.foreground)
        };

        // Construct TextRuns with IME composition underline if marked
        let runs: Vec<TextRun> = if let Some(marked) = marked_range {
            let m_start = input.to_display_offset(marked.start);
            let m_end = input.to_display_offset(marked.end);
            let total_len = display_text.len();
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start.min(total_len),
                    font: style.font(),
                    color: text_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start && m_start < total_len {
                r.push(TextRun {
                    len: (m_end - m_start).min(total_len - m_start),
                    font: style.font(),
                    color: text_color,
                    background_color: None,
                    underline: Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(theme.foreground),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if m_end < total_len {
                r.push(TextRun {
                    len: total_len - m_end,
                    font: style.font(),
                    color: text_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display_text.len(),
                font: style.font(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };

        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        // Compute cursor position in display coordinates
        let cursor_disp_offset = input.to_display_offset(cursor_offset);
        let cursor_x = line.x_for_index(cursor_disp_offset);

        // Auto-scroll horizontal offset so caret stays visible
        let mut scroll_x = input.scroll_x;
        let usable_width = bounds.size.width.max(px(1.0));
        if cursor_x - scroll_x > usable_width - px(4.0) {
            scroll_x = cursor_x - usable_width + px(8.0);
        } else if cursor_x - scroll_x < px(4.0) {
            scroll_x = (cursor_x - px(8.0)).max(px(0.0));
        }

        let sel_start_disp = input.to_display_offset(selected_range.start);
        let sel_end_disp = input.to_display_offset(selected_range.end);
        let sel_start_x = line.x_for_index(sel_start_disp);
        let sel_end_x = line.x_for_index(sel_end_disp);

        let y_offset = if bounds.size.height > line_height {
            (bounds.size.height - line_height) / 2.0
        } else {
            px(0.0)
        };

        // Selection quad
        let mut selections = Vec::new();
        if !selected_range.is_empty() {
            let min_x = sel_start_x.min(sel_end_x);
            let max_x = sel_start_x.max(sel_end_x);
            let sel_left = bounds.left() - scroll_x + min_x;
            let sel_right = bounds.left() - scroll_x + max_x;
            selections.push(fill(
                Bounds::from_corners(
                    point(sel_left, bounds.top() + y_offset),
                    point(sel_right, bounds.top() + y_offset + line_height),
                ),
                theme.ring.opacity(0.30),
            ));
        }

        // Caret is always painted at cursor_x when focused and cursor_visible is true
        let cursor = if is_focused && cursor_visible {
            let cursor_paint_x = bounds.left() - scroll_x + cursor_x;
            Some(fill(
                Bounds::new(
                    point(cursor_paint_x, bounds.top() + y_offset),
                    size(px(1.5), line_height),
                ),
                theme.foreground,
            ))
        } else {
            None
        };

        if input.scroll_x != scroll_x {
            self.input.update(cx, |input, _| {
                input.scroll_x = scroll_x;
            });
        }

        TextPrepaintState {
            line: Some(line),
            multiline_lines: Vec::new(),
            active_line: None,
            cursor,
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
        paint_text_canvas(&self.input, bounds, prepaint, window, cx);
    }
}
