//! Viewport-virtualized, `Rope`/`CodeBuffer`-backed code editor state and GPU canvas.
//!
//! Unlike [`crate::InputState`] (designed for single-line and bounded form inputs backed by
//! `SharedString`), [`CodeEditorState`] binds directly to an `Entity<CodeBuffer>` (`SumTree`
//! `Rope` + `UndoMap`) so every cursor, UTF-16 IME, undo/redo, layout, and paint operation runs
//! in `O(1)` or `O(log N)` time regardless of whether a file is 50 lines or 100,000+ lines.

mod canvas;
mod display_projection;
mod editing;
mod ime;
mod multi_cursor_ops;
mod navigation;
mod render;
#[cfg(test)]
mod tests;
mod vim_snippet_ops;
mod wrap_layout;

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    px, App, Bounds, Context, Entity, FocusHandle, Focusable, Font, Hsla, Pixels,
    Point as GpuiPoint, TextRun, Window,
};

use crate::code_buffer::{Bias, BufferSnapshot, CodeBuffer, Point};
use crate::input::{ensure_input_keybindings, BufferHighlighter, SelectionGranularity};
use anthos_buffer::{DisplayMap, SelectionsCollection, SnippetSession, VimState};

pub use display_projection::{
    buffer_col_to_shaped_col, shaped_col_to_buffer_col, splice_inlays_into_runs, VisibleDisplayLine,
};
pub use navigation::{
    line_end_offset_in, line_range_at_in, next_boundary_in, next_word_boundary_in,
    offset_from_utf16_in, offset_to_utf16_in, previous_boundary_in, previous_word_boundary_in,
    smart_home_offset_in, word_range_at_in,
};
pub use vim_snippet_ops::TextObjectResolver;

/// Snapshot-aware visible-slice highlighter (`(snapshot, start_row, end_row, slice_text, font, fg, cx)`).
pub type SliceHighlighter =
    Arc<dyn Fn(&BufferSnapshot, u32, u32, &str, Font, Hsla, &App) -> Vec<Vec<TextRun>> + Send + Sync>;

type CachedSliceRuns = (
    clock::Global,
    u64,
    u32,
    u32,
    Pixels,
    bool,
    Arc<Vec<Vec<TextRun>>>,
);

/// Interactive multi-line code editor controller backed directly by an `Entity<CodeBuffer>`.
pub struct CodeEditorState {
    pub focus_handle: FocusHandle,
    buffer: Entity<CodeBuffer>,
    pub selected_range: Range<usize>,
    pub selection_reversed: bool,
    pub multi_selections: SelectionsCollection,
    pub display_map: DisplayMap,
    pub marked_range: Option<Range<usize>>,
    pub min_rows: u32,
    pub read_only: bool,
    pub vim_enabled: bool,
    pub vim_state: VimState,
    pub active_snippet: Option<SnippetSession>,
    pub text_object_resolver: Option<TextObjectResolver>,
    pub scroll_x: Pixels,
    pub(crate) is_selecting: bool,
    pub(crate) selection_granularity: SelectionGranularity,
    pub(crate) selection_anchor: Option<Range<usize>>,
    pub(crate) cursor_visible: bool,
    pub(crate) blink_epoch: usize,
    pub(crate) blinking_paused: bool,
    pub(crate) is_focused_last_frame: bool,
    pub(crate) context_menu_pos: Option<GpuiPoint<Pixels>>,
    pub(crate) last_visible_lines: Vec<VisibleDisplayLine>,
    pub(crate) last_line_height: Pixels,
    pub(crate) last_bounds: Option<Bounds<Pixels>>,
    pub highlighter: Option<BufferHighlighter>,
    pub slice_highlighter: Option<SliceHighlighter>,
    pub diagnostic_revision: u64,
    pub(crate) cached_slice_runs: Option<CachedSliceRuns>,
    pub(crate) pending_reveal_row: Option<u32>,
    pub on_change: Option<Arc<dyn Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static>>,
    pub on_save: Option<Arc<dyn Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static>>,
}

impl CodeEditorState {
    pub fn new(buffer: Entity<CodeBuffer>, cx: &mut Context<Self>) -> Self {
        ensure_input_keybindings(cx);
        // Re-render whenever the underlying CodeBuffer entity notifies observers.
        cx.observe(&buffer, |_, _, cx| cx.notify()).detach();
        Self {
            focus_handle: cx.focus_handle(),
            buffer,
            selected_range: 0..0,
            selection_reversed: false,
            multi_selections: SelectionsCollection::new(),
            display_map: DisplayMap::new(),
            marked_range: None,
            min_rows: 18,
            read_only: false,
            vim_enabled: false,
            vim_state: VimState::default(),
            active_snippet: None,
            text_object_resolver: None,
            scroll_x: px(0.0),
            is_selecting: false,
            selection_granularity: SelectionGranularity::Character,
            selection_anchor: None,
            cursor_visible: true,
            blink_epoch: 0,
            blinking_paused: false,
            is_focused_last_frame: false,
            context_menu_pos: None,
            last_visible_lines: Vec::new(),
            last_line_height: px(20.0),
            last_bounds: None,
            highlighter: None,
            slice_highlighter: None,
            diagnostic_revision: 0,
            cached_slice_runs: None,
            pending_reveal_row: None,
            on_change: None,
            on_save: None,
        }
    }

    pub fn buffer(&self) -> &Entity<CodeBuffer> {
        &self.buffer
    }

    /// Rebinds this editor view to a different `Entity<CodeBuffer>`, clamping selection cleanly.
    pub fn set_buffer(&mut self, buffer: Entity<CodeBuffer>, cx: &mut Context<Self>) {
        if self.buffer.entity_id() == buffer.entity_id() {
            return;
        }
        cx.observe(&buffer, |_, _, cx| cx.notify()).detach();
        self.buffer = buffer;
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.multi_selections = SelectionsCollection::new();
        self.display_map = DisplayMap::new();
        self.marked_range = None;
        self.active_snippet = None;
        self.vim_state.clear_pending();
        self.scroll_x = px(0.0);
        self.cached_slice_runs = None;
        self.last_visible_lines.clear();
        self.pending_reveal_row = Some(0);
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    pub fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    /// Computes 1-based `(line, col)` in `O(log N)` via `BufferSnapshot::offset_to_point`,
    /// counting UTF-8 scalar columns strictly on the active line prefix.
    pub fn cursor_line_col(&self, cx: &App) -> (usize, usize) {
        let snap = self.buffer.read(cx).snapshot();
        let cur = snap.clip_offset(self.cursor_offset().min(snap.len()), Bias::Left);
        let pt = snap.offset_to_point(cur);
        let line_start = snap.point_to_offset(Point::new(pt.row, 0));
        let col = snap
            .text_for_range(line_start..cur)
            .flat_map(str::chars)
            .count()
            + 1;
        ((pt.row as usize) + 1, col)
    }

    /// Takes any pending 0-based row reveal request queued by keyboard navigation or edits.
    pub fn take_pending_reveal_row(&mut self) -> Option<u32> {
        self.pending_reveal_row.take()
    }

    /// Moves cursor to 1-based `(line, col)` in `O(log N)` time and queues viewport reveal.
    pub fn jump_to_line_col(&mut self, line_1_based: u32, col_1_based: u32, cx: &mut Context<Self>) {
        let offset = {
            let snap = self.buffer.read(cx).snapshot();
            let max_row = snap.row_count().saturating_sub(1);
            let row = line_1_based.saturating_sub(1).min(max_row);
            let col_byte = col_1_based.saturating_sub(1).min(snap.line_len(row));
            snap.clip_offset(snap.point_to_offset(Point::new(row, col_byte)), Bias::Left)
        };
        self.move_to(offset, cx);
    }

    pub fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let (clamped, row) = {
            let snap = self.buffer.read(cx).snapshot();
            let c = snap.clip_offset(offset.min(snap.len()), Bias::Left);
            (c, snap.offset_to_point(c).row)
        };
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let (clamped, row) = {
            let snap = self.buffer.read(cx).snapshot();
            let c = snap.clip_offset(offset.min(snap.len()), Bias::Left);
            (c, snap.offset_to_point(c).row)
        };
        let anchor = if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        };
        if clamped < anchor {
            self.selected_range = clamped..anchor;
            self.selection_reversed = true;
        } else {
            self.selected_range = anchor..clamped;
            self.selection_reversed = false;
        }
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let len = self.buffer.read(cx).len();
        self.selected_range = 0..len;
        self.selection_reversed = false;
        self.pause_blinking(cx);
        cx.notify();
    }

    /// Selects an exact UTF-8 byte range (e.g., from `SyntaxMap::expand_selection`) and reveals it.
    pub fn select_byte_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let (s, e, row) = {
            let snap = self.buffer.read(cx).snapshot();
            let len = snap.len();
            let s = snap.clip_offset(range.start.min(len), Bias::Left);
            let e = snap.clip_offset(range.end.min(len), Bias::Right).max(s);
            (s, e, snap.offset_to_point(s).row)
        };
        self.selected_range = s..e;
        self.selection_reversed = false;
        self.pending_reveal_row = Some(row);
        self.pause_blinking(cx);
        cx.notify();
    }

    pub(crate) fn clamp_selection_to_buffer(&mut self, cx: &App) {
        let snap = self.buffer.read(cx).snapshot();
        let len = snap.len();
        let s = snap.clip_offset(self.selected_range.start.min(len), Bias::Left);
        let e = snap
            .clip_offset(self.selected_range.end.min(len), Bias::Left)
            .max(s);
        self.selected_range = s..e;
        if let Some(ref m) = self.marked_range {
            let ms = snap.clip_offset(m.start.min(len), Bias::Left);
            let me = snap.clip_offset(m.end.min(len), Bias::Left).max(ms);
            self.marked_range = (me > ms).then_some(ms..me);
        }
    }

    pub(crate) fn trigger_change(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_change {
            let buf = self.buffer.clone();
            let cb_fn = cb.clone();
            window.defer(cx, move |window, cx| {
                cb_fn(&buf, window, cx);
            });
        }
    }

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

impl Focusable for CodeEditorState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
