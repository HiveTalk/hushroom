use gpui::{px, Pixels, ShapedLine, SharedString, TextRun, Window};

pub(super) fn shape_code_lines(
    display_text: &str,
    font_size: Pixels,
    font: gpui::Font,
    text_color: gpui::Hsla,
    custom_runs: Option<&[Vec<TextRun>]>,
    window: &Window,
) -> Vec<(usize, usize, ShapedLine)> {
    let mut out = Vec::new();
    let mut para_start = 0usize;

    for (line_idx, raw_line) in display_text.split('\n').enumerate() {
        let para_end = para_start + raw_line.len();
        if raw_line.is_empty() {
            let run = TextRun {
                len: 0,
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line("".into(), font_size, &[run], None);
            out.push((para_start, para_end, shaped));
        } else {
            let fallback = vec![TextRun {
                len: raw_line.len(),
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let runs_slice: &[TextRun] = custom_runs
                .as_ref()
                .and_then(|all| all.get(line_idx))
                .filter(|r| r.iter().map(|tr| tr.len).sum::<usize>() == raw_line.len())
                .map(|v| v.as_slice())
                .unwrap_or(&fallback);
            let shaped = window.text_system().shape_line(
                SharedString::from(raw_line.to_string()),
                font_size,
                runs_slice,
                None,
            );
            out.push((para_start, para_end, shaped));
        }
        para_start = para_end + 1;
    }

    if out.is_empty() {
        let run = TextRun {
            len: 0,
            font,
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        out.push((
            0,
            0,
            window
                .text_system()
                .shape_line("".into(), font_size, &[run], None),
        ));
    }
    out
}

pub(super) fn shape_multiline_segments(
    display_text: &str,
    font_size: Pixels,
    font: gpui::Font,
    text_color: gpui::Hsla,
    usable_width: Pixels,
    window: &Window,
) -> Vec<(usize, usize, ShapedLine)> {
    let mut out = Vec::new();
    let wrap_w = usable_width.max(px(40.0));
    let mut para_start = 0usize;

    for raw_line in display_text.split('\n') {
        let para_end = para_start + raw_line.len();
        if raw_line.is_empty() {
            let run = TextRun {
                len: 0,
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line("".into(), font_size, &[run], None);
            out.push((para_start, para_end, shaped));
        } else {
            let mut seg_start = para_start;
            while seg_start < para_end {
                let remaining = &display_text[seg_start..para_end];
                let run = TextRun {
                    len: remaining.len(),
                    font: font.clone(),
                    color: text_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let full_shaped = window.text_system().shape_line(
                    SharedString::from(remaining.to_string()),
                    font_size,
                    &[run],
                    None,
                );
                if full_shaped.width <= wrap_w {
                    out.push((seg_start, para_end, full_shaped));
                    break;
                }
                let mut cut = full_shaped.closest_index_for_x(wrap_w);
                if cut == 0 {
                    cut = remaining.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                } else if cut < remaining.len()
                    && let Some(space_pos) = remaining[..cut].rfind(char::is_whitespace)
                    && space_pos > 0
                {
                    cut = space_pos + 1;
                }
                let piece = &remaining[..cut];
                let sub_run = TextRun {
                    len: piece.len(),
                    font: font.clone(),
                    color: text_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let sub_shaped = window.text_system().shape_line(
                    SharedString::from(piece.to_string()),
                    font_size,
                    &[sub_run],
                    None,
                );
                out.push((seg_start, seg_start + cut, sub_shaped));
                seg_start += cut;
            }
        }
        para_start = para_end + 1;
    }

    if out.is_empty() {
        let run = TextRun {
            len: 0,
            font,
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        out.push((
            0,
            0,
            window
                .text_system()
                .shape_line("".into(), font_size, &[run], None),
        ));
    }
    out
}
