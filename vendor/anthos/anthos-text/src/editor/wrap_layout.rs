//! Visual `WrapMap` + `CustomBlock` Canvas Projection & Soft-Wrap Helpers
//! (`anthos_text::editor::wrap_layout`).

use std::sync::Arc;

use anthos_buffer::{DisplayMap, DisplayRowItem, InlayHintSpec};
use anthos_core::Theme;
use gpui::{px, App, Context, Entity, Font, FontStyle, Pixels, SharedString, TextRun, Window};

use crate::code_buffer::{BufferSnapshot, Point};

use super::display_projection::{splice_inlays_into_runs, VisibleDisplayLine};
use super::{BufferHighlighter, CodeEditorState, SliceHighlighter};

impl CodeEditorState {
    pub fn is_soft_wrapped(&self) -> bool {
        self.display_map.wrap_map.wrap_width_cols.is_some()
    }

    /// Toggles visual soft wrapping in [`DisplayMap::wrap_map`] and returns the new wrapped state.
    pub fn toggle_soft_wrap(&mut self, default_cols: u32, cx: &mut Context<Self>) -> bool {
        if self.display_map.wrap_map.wrap_width_cols.is_some() {
            self.display_map.wrap_map.wrap_width_cols = None;
        } else {
            self.display_map.wrap_map.wrap_width_cols = Some(default_cols.max(20));
            self.scroll_x = px(0.0);
        }
        cx.notify();
        self.display_map.wrap_map.wrap_width_cols.is_some()
    }

    /// Returns total visual rows, accounting for soft wraps and custom blocks when active.
    pub fn total_visual_rows(&self, cx: &App) -> u32 {
        if self.display_map.wrap_map.wrap_width_cols.is_some()
            || !self.display_map.blocks().is_empty()
        {
            let snap = self.buffer.read(cx).snapshot();
            self.display_map.snapshot(&snap).display_row_count().max(1)
        } else {
            let rows = self.buffer.read(cx).line_count().max(1);
            let hidden = self.display_map.fold_map.hidden_row_count();
            rows.saturating_sub(hidden).max(1)
        }
    }
}

pub(super) fn slice_line_runs(base_runs: &[TextRun], start: usize, end: usize) -> Vec<TextRun> {
    if base_runs.is_empty() || end <= start {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    for run in base_runs {
        let r_start = pos;
        let r_end = pos + run.len;
        pos = r_end;
        if r_end <= start || r_start >= end {
            continue;
        }
        let take = r_end.min(end) - r_start.max(start);
        if take > 0 {
            let mut cloned = run.clone();
            cloned.len = take;
            out.push(cloned);
        }
    }
    out
}

pub(super) fn wrapped_chunk_byte_spans(
    raw_line: &str,
    wrap_cols: Option<u32>,
) -> Vec<(usize, usize)> {
    let Some(w) = wrap_cols.filter(|&w| w >= 8) else {
        return vec![(0, raw_line.len())];
    };
    if raw_line.is_empty() {
        return vec![(0, 0)];
    }
    let max_c = w as usize;
    let mut spans = Vec::new();
    let mut chunk_start = 0usize;
    let mut chars = 0usize;
    for (idx, _) in raw_line.char_indices() {
        if chars == max_c {
            spans.push((chunk_start, idx));
            chunk_start = idx;
            chars = 0;
        }
        chars += 1;
    }
    if chunk_start < raw_line.len() {
        spans.push((chunk_start, raw_line.len()));
    }
    spans
}

/// Projects `first_display_row..end_display_row` when `WrapMap` or `BlockMap` (`CustomBlock`)
/// is active so [`CodeEditorCanvas`] renders wrapped continuation segments and inline blocks cleanly.
#[allow(clippy::too_many_arguments)]
pub(super) fn project_wrapped_or_block_lines(
    snap: &BufferSnapshot,
    display_map: &DisplayMap,
    first_display_row: u32,
    end_display_row: u32,
    slice_hl: Option<&SliceHighlighter>,
    font: &Font,
    font_size: Pixels,
    theme: &Theme,
    window: &mut Window,
    cx: &App,
) -> Vec<VisibleDisplayLine> {
    let disp_snap = display_map.snapshot(snap);
    let total_disp = disp_snap.display_row_count().max(1);
    let clamped_first = first_display_row.min(total_disp - 1);
    let clamped_end = end_display_row.min(total_disp).max(clamped_first + 1);

    let mut min_buf_row = u32::MAX;
    let mut max_buf_row = 0u32;
    for dr in clamped_first..clamped_end {
        if let Some(DisplayRowItem::BufferLine { buffer_row, .. }) = disp_snap.row_item(dr) {
            min_buf_row = min_buf_row.min(*buffer_row);
            max_buf_row = max_buf_row.max(*buffer_row);
        }
    }

    let (ctx_start_row, syntax_runs, slice_lines) = if min_buf_row <= max_buf_row {
        let total_rows = snap.row_count().max(1);
        let ctx_start = min_buf_row.saturating_sub(24);
        let end_buf = (max_buf_row + 1).min(total_rows);
        let s_off = snap.point_to_offset(Point::new(ctx_start, 0));
        let e_off = snap.point_to_offset(Point::new(end_buf - 1, snap.line_len(end_buf - 1)));
        let text: String = snap.text_for_range(s_off..e_off).collect();
        let runs = slice_hl
            .map(|shl| Arc::new(shl(snap, ctx_start, end_buf, &text, font.clone(), theme.foreground, cx)));
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        (ctx_start, runs, lines)
    } else {
        (0, None, Vec::new())
    };

    let inlay_fg = theme.muted_foreground;
    let inlay_bg = theme.muted.opacity(0.45);
    let ghost_fg = theme.muted_foreground.opacity(0.65);
    let mut out = Vec::with_capacity((clamped_end - clamped_first) as usize);

    for dr in clamped_first..clamped_end {
        match disp_snap.row_item(dr) {
            Some(DisplayRowItem::CustomBlock(blk)) => {
                let label = format!("  [{:?}] {}", blk.kind, blk.content);
                let run = TextRun {
                    len: label.len(),
                    font: Font {
                        style: FontStyle::Italic,
                        ..font.clone()
                    },
                    color: theme.muted_foreground,
                    background_color: Some(theme.muted.opacity(0.30)),
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(label),
                    font_size,
                    &[run],
                    None,
                );
                out.push(VisibleDisplayLine {
                    display_row: dr,
                    buffer_row: 0,
                    seg_start: 0,
                    seg_end: 0,
                    is_wrapped_continuation: false,
                    is_custom_block: true,
                    fold_hidden_lines: None,
                    inlays: Vec::new(),
                    shaped,
                });
            }
            Some(DisplayRowItem::BufferLine {
                buffer_row,
                wrap_subrow,
                folded_placeholder,
                ..
            }) => {
                let row = *buffer_row;
                let rel_idx = row.saturating_sub(ctx_start_row) as usize;
                let raw_line = slice_lines.get(rel_idx).map(String::as_str).unwrap_or("");
                let spans = wrapped_chunk_byte_spans(raw_line, display_map.wrap_map.wrap_width_cols);
                let (c_start, c_end) = spans
                    .get(*wrap_subrow as usize)
                    .copied()
                    .unwrap_or((raw_line.len(), raw_line.len()));
                let chunk_str = &raw_line[c_start..c_end];
                let row_base = snap.point_to_offset(Point::new(row, 0));
                let seg_start = row_base + c_start;
                let seg_end = row_base + c_end;

                let base_runs: &[TextRun] = syntax_runs
                    .as_ref()
                    .and_then(|v| v.get(rel_idx))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let chunk_runs = slice_line_runs(base_runs, c_start, c_end);

                let local_inlays: Vec<InlayHintSpec> = display_map
                    .inlay_map
                    .inlays_for_row(row)
                    .iter()
                    .filter_map(|sp| {
                        let col = sp.point.column as usize;
                        (col >= c_start && col <= c_end).then(|| {
                            let mut shifted = sp.clone();
                            shifted.point.column = (col - c_start) as u32;
                            shifted
                        })
                    })
                    .collect();

                let is_last_sub = *wrap_subrow as usize + 1 == spans.len();
                let fold_hidden_lines = is_last_sub
                    .then(|| {
                        display_map
                            .fold_map
                            .fold_at_header(row)
                            .map(|f| f.end_row.saturating_sub(f.start_row))
                    })
                    .flatten();
                let fold_badge = is_last_sub
                    .then(|| folded_placeholder.as_deref())
                    .flatten()
                    .map(|p| format!(" {p}"));

                let (proj_text, proj_runs) = splice_inlays_into_runs(
                    chunk_str,
                    &chunk_runs,
                    &local_inlays,
                    fold_badge.as_deref(),
                    font,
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
                out.push(VisibleDisplayLine {
                    display_row: dr,
                    buffer_row: row,
                    seg_start,
                    seg_end,
                    is_wrapped_continuation: *wrap_subrow > 0,
                    is_custom_block: false,
                    fold_hidden_lines,
                    inlays: local_inlays,
                    shaped,
                });
            }
            None => {}
        }
    }
    out
}

/// Resolves or populates the editor's cached slice highlight runs for unwrapped rendering.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_cached_slice_runs(
    editor: &Entity<CodeEditorState>,
    snap: &BufferSnapshot,
    diag_rev: u64,
    ctx_start_row: u32,
    end_buf_row: u32,
    slice_text: &str,
    slice_hl: Option<&SliceHighlighter>,
    highlighter: Option<&BufferHighlighter>,
    font: &Font,
    font_size: Pixels,
    theme: &Theme,
    cx: &mut App,
) -> Option<Arc<Vec<Vec<TextRun>>>> {
    if snap.is_empty() {
        return None;
    }
    let reuse = editor.read(cx).cached_slice_runs.as_ref().and_then(
        |(ver, drev, cs, ce, fsz, dark, runs)| {
            (ver == snap.version()
                && *drev == diag_rev
                && *cs == ctx_start_row
                && *ce == end_buf_row
                && *fsz == font_size
                && *dark == theme.is_dark)
                .then(|| runs.clone())
        },
    );
    if reuse.is_some() {
        return reuse;
    }
    let computed = if let Some(shl) = slice_hl {
        Arc::new(shl(
            snap,
            ctx_start_row,
            end_buf_row,
            slice_text,
            font.clone(),
            theme.foreground,
            cx,
        ))
    } else if let Some(hl) = highlighter {
        Arc::new(hl(slice_text, font.clone(), theme.foreground, cx))
    } else {
        return None;
    };
    let ver = snap.version().clone();
    let ret = computed.clone();
    editor.update(cx, |ed, _| {
        ed.cached_slice_runs = Some((
            ver,
            diag_rev,
            ctx_start_row,
            end_buf_row,
            font_size,
            theme.is_dark,
            computed,
        ));
    });
    Some(ret)
}

#[cfg(test)]
mod tests {
    use anthos_buffer::{BlockPlacement, CodeBuffer, CustomBlockKind};

    use super::*;

    #[test]
    fn computes_wrapped_byte_spans_and_block_visual_row_count() {
        let spans = wrapped_chunk_byte_spans("abcdefghij1234567890xy", Some(10));
        assert_eq!(spans, vec![(0, 10), (10, 20), (20, 22)]);

        let buf = CodeBuffer::new("line one long enough to wrap twice at twenty cols\nline two\n");
        let snap = buf.snapshot();
        let mut dm = DisplayMap::new();
        dm.wrap_map.wrap_width_cols = Some(20);
        dm.insert_block(BlockPlacement::AboveRow(1), 2, CustomBlockKind::DiagnosticLens, "1 reference");
        let ds = dm.snapshot(&snap);
        assert!(ds.display_row_count() >= 6);
    }
}
