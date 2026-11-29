//! Syntax highlight run partitioning, `SyntaxMap` `Anchor` slice interpolation, and wavy GPU
//! diagnostic underline (`gpui::UnderlineStyle`) overlay for [`super::CodeEditor`].

use std::ops::Range;
use std::sync::{Arc, RwLock};

use anthos_core::{ActiveTheme, SyntaxTheme};
use anthos_syntax::{highlight_ranges, SyntaxLang, SyntaxMap};
use anthos_text::{BufferHighlighter, Point, SliceHighlighter};
use gpui::{px, Font, HighlightStyle, Hsla, SharedString, TextRun, UnderlineStyle};

/// Inline 1-based line/column diagnostic span rendered as a wavy underline inside `CodeEditor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorLineDiagnostic {
    pub line: u32,
    pub start_col: u32,
    pub end_col: u32,
    pub is_error: bool,
    pub message: SharedString,
}

fn col_1_based_to_byte(raw_line: &str, col_1_based: u32) -> usize {
    let target_chars = col_1_based.saturating_sub(1) as usize;
    if target_chars == 0 {
        return 0;
    }
    raw_line
        .char_indices()
        .nth(target_chars)
        .map_or(raw_line.len(), |(idx, _)| idx)
}

fn overlay_wavy_underline(
    runs: Vec<TextRun>,
    raw_line: &str,
    diag_range: Range<usize>,
    color: Hsla,
) -> Vec<TextRun> {
    let s_byte = diag_range.start.min(raw_line.len());
    let e_byte = diag_range.end.min(raw_line.len()).max(s_byte);
    if s_byte >= e_byte {
        return runs;
    }
    let wavy = UnderlineStyle {
        thickness: px(1.5),
        color: Some(color),
        wavy: true,
    };
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut cursor = 0usize;

    for run in runs {
        let r_start = cursor;
        let r_end = cursor + run.len;
        cursor = r_end;

        if r_end <= s_byte || r_start >= e_byte {
            out.push(run);
            continue;
        }
        if r_start < s_byte {
            let mut prefix = run.clone();
            prefix.len = s_byte - r_start;
            out.push(prefix);
        }
        let mid_s = r_start.max(s_byte);
        let mid_e = r_end.min(e_byte);
        if mid_e > mid_s {
            let mut mid = run.clone();
            mid.len = mid_e - mid_s;
            mid.underline = Some(wavy);
            out.push(mid);
        }
        if r_end > e_byte {
            let mut suffix = run;
            suffix.len = r_end - e_byte;
            out.push(suffix);
        }
    }
    out
}

/// Partition `source` line-by-line from relative `(Range<usize>, HighlightStyle)` spans and overlay
/// any wavy [`EditorLineDiagnostic`] squiggles for lines starting at `first_line_1_based`.
#[allow(clippy::too_many_arguments)]
pub fn build_syntax_runs_from_spans(
    source: &str,
    spans: &[(Range<usize>, HighlightStyle)],
    first_line_1_based: u32,
    diagnostics: &[EditorLineDiagnostic],
    base_font: Font,
    default_color: Hsla,
    error_color: Hsla,
    warning_color: Hsla,
) -> Vec<Vec<TextRun>> {
    let mut result = Vec::new();
    let mut span_idx = 0usize;
    let mut line_start = 0usize;

    for (rel_row, raw_line) in source.split('\n').enumerate() {
        let line_end = line_start + raw_line.len();
        let line_no = first_line_1_based + (rel_row as u32);
        if raw_line.is_empty() {
            result.push(Vec::new());
            line_start = line_end + 1;
            continue;
        }

        while span_idx < spans.len() && spans[span_idx].0.end <= line_start {
            span_idx += 1;
        }

        let mut runs = Vec::new();
        let mut cursor = line_start;
        let mut idx = span_idx;

        while idx < spans.len() && spans[idx].0.start < line_end {
            let (ref r, ref hl) = spans[idx];
            let s = r.start.max(line_start);
            let e = r.end.min(line_end);
            if s > cursor {
                runs.push(TextRun {
                    len: s - cursor,
                    font: base_font.clone(),
                    color: default_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if e > s {
                let mut f = base_font.clone();
                if let Some(w) = hl.font_weight {
                    f.weight = w;
                }
                if let Some(st) = hl.font_style {
                    f.style = st;
                }
                runs.push(TextRun {
                    len: e - s,
                    font: f,
                    color: hl.color.unwrap_or(default_color),
                    background_color: hl.background_color,
                    underline: hl.underline,
                    strikethrough: hl.strikethrough,
                });
                cursor = e;
            }
            if r.end <= line_end {
                idx += 1;
            } else {
                break;
            }
        }

        if cursor < line_end {
            runs.push(TextRun {
                len: line_end - cursor,
                font: base_font.clone(),
                color: default_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }

        for diag in diagnostics.iter().filter(|d| d.line == line_no) {
            let mut sb = col_1_based_to_byte(raw_line, diag.start_col);
            let mut eb = col_1_based_to_byte(raw_line, diag.end_col);
            if eb <= sb {
                let non_ws = raw_line.len() - raw_line.trim_start().len();
                sb = sb.max(non_ws).min(raw_line.len());
                eb = raw_line.len();
            }
            let sq_color = if diag.is_error { error_color } else { warning_color };
            runs = overlay_wavy_underline(runs, raw_line, sb..eb, sq_color);
        }

        result.push(runs);
        line_start = line_end + 1;
    }

    result
}

/// Map [`anthos_syntax::highlight_ranges`] over `source` into exact per-line [`TextRun`] slices.
pub fn build_syntax_runs_with_palette(
    source: &str,
    lang: SyntaxLang,
    base_font: Font,
    default_color: Hsla,
    palette: &SyntaxTheme,
) -> Vec<Vec<TextRun>> {
    let spans = highlight_ranges(source, lang, palette);
    build_syntax_runs_from_spans(
        source,
        &spans,
        1,
        &[],
        base_font,
        default_color,
        default_color,
        default_color,
    )
}

/// Construct a [`BufferHighlighter`] closure bound to `lang` that reads `cx.theme().syntax`.
pub fn make_syntax_highlighter(lang: SyntaxLang) -> BufferHighlighter {
    Arc::new(move |src, font, default_color, cx| {
        build_syntax_runs_with_palette(src, lang, font, default_color, &cx.theme().syntax)
    })
}

/// Construct a [`SliceHighlighter`] backed by an incremental [`SyntaxMap`] (`Anchor` interpolation)
/// and live [`EditorLineDiagnostic`] wavy squiggles.
pub fn make_slice_highlighter(
    syntax_map: Option<Arc<RwLock<SyntaxMap>>>,
    lang: SyntaxLang,
    diagnostics: Arc<Vec<EditorLineDiagnostic>>,
) -> SliceHighlighter {
    Arc::new(move |snap, ctx_start_row, end_row, slice_text, font, default_color, cx| {
        let theme = cx.theme();
        let slice_start = snap.point_to_offset(Point::new(ctx_start_row, 0));
        let last_r = end_row.saturating_sub(1);
        let slice_end = snap.point_to_offset(Point::new(last_r, snap.line_len(last_r)));

        let spans = if let Some(ref sm_lock) = syntax_map
            && let Ok(sm) = sm_lock.read()
            && sm.lang() == lang
        {
            sm.interpolate_highlights_in_range(snap, slice_start..slice_end, &theme.syntax)
        } else {
            highlight_ranges(slice_text, lang, &theme.syntax)
        };

        build_syntax_runs_from_spans(
            slice_text,
            &spans,
            ctx_start_row + 1,
            &diagnostics,
            font,
            default_color,
            theme.destructive,
            theme.status_warning(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anthos_core::{Appearance, BaseColor, Theme};

    #[test]
    fn syntax_line_runs_partition_every_line_byte_for_byte() {
        let src = "pub fn greet(name: &str) -> String {\n    /* multi-line\n       comment */\n    format!(\"hi {name}\")\n}\n";
        let theme = Theme::new(BaseColor::Zinc, Appearance::Dark);
        let font = gpui::font("Cascadia Code");
        let diags = vec![EditorLineDiagnostic {
            line: 4,
            start_col: 5,
            end_col: 12,
            is_error: true,
            message: "type mismatch".into(),
        }];
        let spans = highlight_ranges(src, SyntaxLang::Rust, &theme.syntax);
        let per_line = build_syntax_runs_from_spans(
            src,
            &spans,
            1,
            &diags,
            font,
            theme.foreground,
            theme.destructive,
            theme.status_warning(),
        );
        let lines: Vec<&str> = src.split('\n').collect();
        assert_eq!(per_line.len(), lines.len());
        for (runs, raw) in per_line.iter().zip(lines.iter()) {
            let sum: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(sum, raw.len());
        }
        assert!(
            per_line[3].iter().any(|r| r.underline.is_some_and(|u| u.wavy)),
            "line 4 should carry a wavy diagnostic underline"
        );
    }
}
