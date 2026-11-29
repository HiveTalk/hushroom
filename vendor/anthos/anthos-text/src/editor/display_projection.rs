//! Live `DisplayMap` Visual Projection for [`CodeEditorCanvas`](super::canvas::CodeEditorCanvas)
//! & Mouse/Cursor Coordinate Mapping (`display_projection`).

use std::ops::Range;

use anthos_buffer::{InlayHintSpec, InlayKind};
use anthos_core::Theme;
use gpui::{
    fill, point, px, size, Bounds, Font, FontStyle, Hsla, PaintQuad, Pixels, ShapedLine, TextRun,
};

/// Shaped visible display row linking visual screen coordinates back to a buffer row & byte span.
pub struct VisibleDisplayLine {
    pub display_row: u32,
    pub buffer_row: u32,
    pub seg_start: usize,
    pub seg_end: usize,
    pub is_wrapped_continuation: bool,
    pub is_custom_block: bool,
    pub fold_hidden_lines: Option<u32>,
    pub inlays: Vec<InlayHintSpec>,
    pub shaped: ShapedLine,
}

/// Formats an [`InlayHintSpec`] with optional left/right padding spaces.
pub fn formatted_inlay_text(spec: &InlayHintSpec) -> String {
    spec.rendered_text()
}

fn clamp_char_boundary(s: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Maps a UTF-8 byte column within a raw buffer line to the corresponding byte index in the
/// spliced `ShapedLine` string (including inline type/parameter inlays and ghost predictions).
pub fn buffer_col_to_shaped_col(
    buffer_col: u32,
    raw_len: usize,
    inlays: &[InlayHintSpec],
) -> usize {
    let base = (buffer_col as usize).min(raw_len);
    let extra_bytes: usize = inlays
        .iter()
        .filter(|spec| {
            let c = (spec.point.column as usize).min(raw_len);
            match spec.kind {
                InlayKind::EditPredictionGhost => c < base,
                InlayKind::Type | InlayKind::Parameter => c <= base,
            }
        })
        .map(|spec| formatted_inlay_text(spec).len())
        .sum();
    base + extra_bytes
}

/// Inverse-maps a byte index inside a spliced `ShapedLine` back to a clamped buffer byte column.
pub fn shaped_col_to_buffer_col(
    shaped_col: usize,
    raw_len: usize,
    inlays: &[InlayHintSpec],
) -> u32 {
    if inlays.is_empty() {
        return shaped_col.min(raw_len) as u32;
    }
    let mut sorted: Vec<&InlayHintSpec> = inlays.iter().collect();
    sorted.sort_by_key(|s| (s.point.column as usize).min(raw_len));

    let mut shifted = 0usize;
    for spec in sorted {
        let c = (spec.point.column as usize).min(raw_len);
        let inlay_start = c + shifted;
        let ilen = formatted_inlay_text(spec).len();
        if shaped_col < inlay_start {
            break;
        }
        if shaped_col < inlay_start + ilen {
            return c as u32;
        }
        shifted += ilen;
    }
    shaped_col.saturating_sub(shifted).min(raw_len) as u32
}

/// Splices inline [`InlayHintSpec`] runs and an optional trailing `fold_badge` into syntax-colored
/// `base_runs` while preserving exact `raw_line` UTF-8 run boundaries.
#[allow(clippy::too_many_arguments)]
pub fn splice_inlays_into_runs(
    raw_line: &str,
    base_runs: &[TextRun],
    inlays: &[InlayHintSpec],
    fold_badge: Option<&str>,
    font: &Font,
    fg: Hsla,
    inlay_fg: Hsla,
    inlay_bg: Hsla,
    ghost_fg: Hsla,
) -> (String, Vec<TextRun>) {
    let base_sum: usize = base_runs.iter().map(|r| r.len).sum();
    let effective_valid = !base_runs.is_empty() && base_sum == raw_line.len();

    if inlays.is_empty() && fold_badge.is_none() {
        if raw_line.is_empty() {
            return (
                String::new(),
                vec![TextRun {
                    len: 0,
                    font: font.clone(),
                    color: fg,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
            );
        }
        if effective_valid {
            return (raw_line.to_string(), base_runs.to_vec());
        }
        return (
            raw_line.to_string(),
            vec![TextRun {
                len: raw_line.len(),
                font: font.clone(),
                color: fg,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
        );
    }

    let fallback = [TextRun {
        len: raw_line.len(),
        font: font.clone(),
        color: fg,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let src_runs: &[TextRun] = if raw_line.is_empty() {
        &[]
    } else if effective_valid {
        base_runs
    } else {
        &fallback
    };

    let mut sorted: Vec<(usize, &InlayHintSpec)> = inlays
        .iter()
        .map(|spec| (clamp_char_boundary(raw_line, spec.point.column as usize), spec))
        .collect();
    sorted.sort_by_key(|(col, _)| *col);

    let extra_cap: usize = sorted.iter().map(|(_, s)| formatted_inlay_text(s).len()).sum::<usize>()
        + fold_badge.map_or(0, str::len);
    let mut out_text = String::with_capacity(raw_line.len() + extra_cap);
    let mut out_runs = Vec::with_capacity(src_runs.len() + sorted.len() * 2 + 2);

    let mut run_idx = 0usize;
    let mut run_rem = src_runs.first().map_or(0, |r| r.len);
    let mut raw_pos = 0usize;

    let emit_raw_span = |target: usize,
                         raw_pos: &mut usize,
                         run_idx: &mut usize,
                         run_rem: &mut usize,
                         out_text: &mut String,
                         out_runs: &mut Vec<TextRun>| {
        while *raw_pos < target && *run_idx < src_runs.len() {
            if *run_rem == 0 {
                *run_idx += 1;
                *run_rem = src_runs.get(*run_idx).map_or(0, |r| r.len);
                continue;
            }
            let take = (target - *raw_pos).min(*run_rem);
            if take > 0 {
                out_text.push_str(&raw_line[*raw_pos..*raw_pos + take]);
                let mut cloned = src_runs[*run_idx].clone();
                cloned.len = take;
                out_runs.push(cloned);
                *raw_pos += take;
                *run_rem -= take;
            }
        }
    };

    for (col, spec) in sorted {
        emit_raw_span(
            col,
            &mut raw_pos,
            &mut run_idx,
            &mut run_rem,
            &mut out_text,
            &mut out_runs,
        );
        let txt = formatted_inlay_text(spec);
        if !txt.is_empty() {
            let (inlay_font, color, bg) = match spec.kind {
                InlayKind::EditPredictionGhost => (
                    Font {
                        style: FontStyle::Italic,
                        ..font.clone()
                    },
                    ghost_fg,
                    None,
                ),
                InlayKind::Type | InlayKind::Parameter => (font.clone(), inlay_fg, Some(inlay_bg)),
            };
            out_runs.push(TextRun {
                len: txt.len(),
                font: inlay_font,
                color,
                background_color: bg,
                underline: None,
                strikethrough: None,
            });
            out_text.push_str(&txt);
        }
    }

    emit_raw_span(
        raw_line.len(),
        &mut raw_pos,
        &mut run_idx,
        &mut run_rem,
        &mut out_text,
        &mut out_runs,
    );

    if let Some(badge) = fold_badge
        && !badge.is_empty()
    {
        out_runs.push(TextRun {
            len: badge.len(),
            font: font.clone(),
            color: inlay_fg,
            background_color: Some(inlay_bg),
            underline: None,
            strikethrough: None,
        });
        out_text.push_str(badge);
    }

    if out_text.is_empty() {
        out_runs.push(TextRun {
            len: 0,
            font: font.clone(),
            color: fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }

    (out_text, out_runs)
}

/// Computes primary selection, active-line highlight, and primary cursor `PaintQuad`s over
/// shaped [`VisibleDisplayLine`] rows (including spliced inlay offsets).
#[allow(clippy::too_many_arguments)]
pub(super) fn append_primary_selection_and_cursor_quads(
    visible_lines: &[VisibleDisplayLine],
    selected_range: &Range<usize>,
    cursor_offset: usize,
    cursor_row: u32,
    bounds: &Bounds<Pixels>,
    scroll_x: Pixels,
    line_height: Pixels,
    is_focused: bool,
    cursor_visible: bool,
    block_cursor: bool,
    theme: &Theme,
    selections_out: &mut Vec<PaintQuad>,
    cursors_out: &mut Vec<PaintQuad>,
) -> Option<PaintQuad> {
    let mut active_line = None;
    for (idx, vl) in visible_lines.iter().enumerate() {
        if vl.is_custom_block {
            continue;
        }
        let row_top = bounds.top() + line_height * (vl.display_row as f32);
        let raw_len = vl.seg_end.saturating_sub(vl.seg_start);
        if !selected_range.is_empty() {
            let s0 = selected_range.start.max(vl.seg_start);
            let s1 = selected_range.end.min(vl.seg_end);
            let next_cont = visible_lines
                .get(idx + 1)
                .is_some_and(|n| !n.is_custom_block && n.buffer_row == vl.buffer_row && n.is_wrapped_continuation);
            let newline_selected = !next_cont
                && selected_range.start <= vl.seg_end
                && selected_range.end > vl.seg_end;
            if s1 > s0 || newline_selected {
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
                let mut x1 = vl.shaped.x_for_index(sh1);
                if newline_selected {
                    x1 += px(6.0);
                }
                selections_out.push(fill(
                    Bounds::from_corners(
                        point(bounds.left() - scroll_x + x0, row_top),
                        point(
                            bounds.left() - scroll_x + x1.max(x0 + px(4.0)),
                            row_top + line_height,
                        ),
                    ),
                    theme.ring.opacity(0.30),
                ));
            }
        }
        let next_same_row_starts_at_cursor = visible_lines.get(idx + 1).is_some_and(|n| {
            !n.is_custom_block && n.buffer_row == vl.buffer_row && cursor_offset >= n.seg_start
        });
        let cursor_on_seg = is_focused
            && vl.buffer_row == cursor_row
            && cursor_offset >= vl.seg_start
            && cursor_offset <= vl.seg_end
            && !next_same_row_starts_at_cursor;
        if cursor_on_seg {
            active_line = Some(fill(
                Bounds::new(
                    point(bounds.left(), row_top),
                    size(bounds.size.width, line_height),
                ),
                theme.accent.opacity(0.30),
            ));
            if cursor_visible {
                let local_off = cursor_offset.saturating_sub(vl.seg_start).min(raw_len);
                let sh_cur = buffer_col_to_shaped_col(local_off as u32, raw_len, &vl.inlays);
                let cx_px = vl.shaped.x_for_index(sh_cur);
                let (cur_w, cur_bg) = if block_cursor {
                    (px(8.0), theme.foreground.opacity(0.45))
                } else {
                    (px(1.5), theme.foreground)
                };
                cursors_out.push(fill(
                    Bounds::new(
                        point(bounds.left() - scroll_x + cx_px, row_top),
                        size(cur_w, line_height),
                    ),
                    cur_bg,
                ));
            }
        }
    }
    active_line
}
