use std::ops::Range;

use gpui::{point, Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use super::state::InputState;

impl EntityInputHandler for InputState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());
        actual_range.replace(self.range_to_utf16(&(start..end)));
        Some(self.content[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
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
        if self.disabled || self.read_only {
            return;
        }

        self.push_history();

        let sanitized =
            if !self.multiline && (new_text.contains('\n') || new_text.contains('\r')) {
                new_text
                    .replace("\r\n", " ")
                    .replace('\n', " ")
                    .replace('\r', " ")
            } else {
                new_text.to_string()
            };

        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());

        let mut next_content = String::with_capacity(self.content.len() + sanitized.len());
        next_content.push_str(&self.content[..start]);
        next_content.push_str(&sanitized);
        next_content.push_str(&self.content[end..]);

        if let Some(max) = self.max_length {
            if next_content.chars().count() > max {
                return;
            }
        }

        let new_offset = start + sanitized.len();
        self.content = next_content.into();
        self.selected_range = new_offset..new_offset;
        self.selection_reversed = false;
        self.marked_range = None;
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
        if self.disabled || self.read_only {
            return;
        }

        self.push_history();

        let sanitized =
            if !self.multiline && (new_text.contains('\n') || new_text.contains('\r')) {
                new_text
                    .replace("\r\n", " ")
                    .replace('\n', " ")
                    .replace('\r', " ")
            } else {
                new_text.to_string()
            };

        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let start = range.start.min(self.content.len());
        let end = range.end.min(self.content.len());

        let mut next_content = String::with_capacity(self.content.len() + sanitized.len());
        next_content.push_str(&self.content[..start]);
        next_content.push_str(&sanitized);
        next_content.push_str(&self.content[end..]);

        self.content = next_content.into();
        if !sanitized.is_empty() {
            self.marked_range = Some(start..start + sanitized.len());
        } else {
            self.marked_range = None;
        }

        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|new_r| (new_r.start + start)..(new_r.end + start))
            .unwrap_or_else(|| (start + sanitized.len())..(start + sanitized.len()));

        self.pause_blinking(cx);
        cx.notify();

        self.trigger_change(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let start_disp = self.to_display_offset(range.start);
        let end_disp = self.to_display_offset(range.end);
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(start_disp),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(end_disp),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        let utf8_index = last_layout.index_for_x(point.x - line_point.x + self.scroll_x)?;
        let content_utf8 = self.from_display_offset(utf8_index);
        Some(self.offset_to_utf16(content_utf8))
    }
}
