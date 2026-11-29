use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anthos_core::Instant;

use gpui::{
    px, App, Bounds, Context, FocusHandle, Focusable, Pixels, Point, ShapedLine, SharedString,
    TextRun, Window,
};

use super::actions::ensure_input_keybindings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGranularity {
    Character,
    Word,
    Line,
}

#[derive(Clone, Debug)]
pub struct HistoryRecord {
    pub content: SharedString,
    pub cursor: usize,
}

/// Optional syntax-run callback mapping an entire multi-line buffer into per-line [`TextRun`] slices.
pub type BufferHighlighter =
    Arc<dyn Fn(&str, gpui::Font, gpui::Hsla, &App) -> Vec<Vec<TextRun>> + Send + Sync>;

/// The state of an interactive single-line or multi-line text input.
pub struct InputState {
    pub focus_handle: FocusHandle,
    pub content: SharedString,
    pub placeholder: SharedString,
    pub selected_range: Range<usize>,
    pub selection_reversed: bool,
    pub marked_range: Option<Range<usize>>,
    pub masked: bool,
    pub multiline: bool,
    pub chromeless: bool,
    pub code_mode: bool,
    pub min_rows: u32,
    pub visual_row_count: usize,
    pub disabled: bool,
    pub read_only: bool,
    pub max_length: Option<usize>,
    pub scroll_x: Pixels,
    pub scroll_y: Pixels,
    pub is_selecting: bool,
    pub selection_granularity: SelectionGranularity,
    pub selection_anchor_word: Option<Range<usize>>,
    pub cursor_visible: bool,
    pub blink_epoch: usize,
    pub blinking_paused: bool,
    pub is_focused_last_frame: bool,
    pub preferred_column_x: Option<Pixels>,
    pub context_menu_pos: Option<Point<Pixels>>,
    pub last_layout: Option<ShapedLine>,
    pub last_lines: Vec<(usize, usize, ShapedLine)>,
    pub last_line_height: Pixels,
    pub last_bounds: Option<Bounds<Pixels>>,
    pub undo_stack: Vec<HistoryRecord>,
    pub redo_stack: Vec<HistoryRecord>,
    pub last_edit_time: Option<Instant>,
    pub highlighter: Option<BufferHighlighter>,
    pub cached_code_runs: Option<(SharedString, Pixels, bool, Arc<Vec<Vec<TextRun>>>)>,
    pub on_change: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    pub on_submit: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    pub on_save: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
}

impl InputState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        ensure_input_keybindings(cx);
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: "".into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            masked: false,
            multiline: false,
            chromeless: false,
            code_mode: false,
            min_rows: 3,
            visual_row_count: 1,
            disabled: false,
            read_only: false,
            max_length: None,
            scroll_x: px(0.0),
            scroll_y: px(0.0),
            is_selecting: false,
            selection_granularity: SelectionGranularity::Character,
            selection_anchor_word: None,
            cursor_visible: true,
            blink_epoch: 0,
            blinking_paused: false,
            is_focused_last_frame: false,
            preferred_column_x: None,
            context_menu_pos: None,
            last_layout: None,
            last_lines: Vec::new(),
            last_line_height: px(20.0),
            last_bounds: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_edit_time: None,
            highlighter: None,
            cached_code_runs: None,
            on_change: None,
            on_submit: None,
            on_save: None,
        }
    }

    pub fn cursor_line_col(&self) -> (usize, usize) {
        let cur = self.cursor_offset().min(self.content.len());
        let prefix = &self.content[..cur];
        let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
        let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
        let col = prefix[line_start..].chars().count() + 1;
        (line, col)
    }

    pub fn set_content(&mut self, content: impl Into<SharedString>, cx: &mut Context<Self>) {
        let content: SharedString = content.into();
        self.content = if !self.multiline {
            content
                .replace("\r\n", " ")
                .replace('\n', " ")
                .replace('\r', " ")
                .into()
        } else {
            content
        };
        let len = self.content.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        if self.is_focused_last_frame {
            self.pause_blinking(cx);
        } else {
            self.cursor_visible = true;
        }
        cx.notify();
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        cx.notify();
    }

    pub fn set_multiline(&mut self, multiline: bool, cx: &mut Context<Self>) {
        self.multiline = multiline;
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    pub fn set_max_length(&mut self, max_length: Option<usize>) {
        self.max_length = max_length;
    }

    pub fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.preferred_column_x = None;
        self.pause_blinking(cx);
        cx.notify();
    }

    pub fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        let anchor = if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        };

        if offset < anchor {
            self.selected_range = offset..anchor;
            self.selection_reversed = true;
        } else {
            self.selected_range = anchor..offset;
            self.selection_reversed = false;
        }
        self.preferred_column_x = None;
        self.pause_blinking(cx);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.pause_blinking(cx);
        cx.notify();
    }

    // Caret blink state machine
    pub fn pause_blinking(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blinking_paused = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    if this.blink_epoch == epoch {
                        this.blinking_paused = false;
                        this.schedule_next_blink(epoch, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn schedule_next_blink(&mut self, epoch: usize, cx: &mut Context<Self>) {
        if self.blink_epoch != epoch || self.blinking_paused || !self.is_focused_last_frame {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(530))
                .await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    if this.blink_epoch == epoch
                        && !this.blinking_paused
                        && this.is_focused_last_frame
                    {
                        this.cursor_visible = !this.cursor_visible;
                        cx.notify();
                        this.schedule_next_blink(epoch, cx);
                    }
                });
            }
        })
        .detach();
    }
}

impl Focusable for InputState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
