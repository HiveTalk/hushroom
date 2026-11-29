//! Automatic Indentation Alignment (`Reindenter`) for Fuzzy Agent Edits.
//!
//! Computes leading whitespace deltas (`Spaces(isize)` or `Tabs(isize)`) between aligned
//! `(buffer_row, query_row)` pairs so LLM replacements with 2-space, 4-space, or tab drift
//! land with the exact surrounding indentation of the target buffer.

use crate::code_buffer::{BufferSnapshot, Point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentDelta {
    Spaces(isize),
    Tabs(isize),
}

impl IndentDelta {
    pub fn is_zero(self) -> bool {
        matches!(self, Self::Spaces(0) | Self::Tabs(0))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineIndent {
    pub spaces: usize,
    pub tabs: usize,
    pub blank: bool,
}

impl LineIndent {
    pub fn from_line(line: &str) -> Self {
        let mut spaces = 0usize;
        let mut tabs = 0usize;
        for b in line.bytes() {
            match b {
                b' ' => spaces += 1,
                b'\t' => tabs += 1,
                b'\r' | b'\n' => {}
                _ => {
                    return Self {
                        spaces,
                        tabs,
                        blank: false,
                    };
                }
            }
        }
        Self {
            spaces,
            tabs,
            blank: true,
        }
    }

    pub fn byte_len(self) -> usize {
        self.spaces + self.tabs
    }
}

/// Computes the indentation shift needed to transform `query` indentation into `buffer` indentation.
pub fn compute_indent_delta(buf_indent: LineIndent, query_indent: LineIndent) -> Option<IndentDelta> {
    if buf_indent.blank || query_indent.blank {
        return None;
    }
    if buf_indent.tabs > 0 && buf_indent.spaces == 0 {
        let query_units = if query_indent.tabs > 0 && query_indent.spaces == 0 {
            query_indent.tabs
        } else {
            infer_space_indent_units(query_indent.spaces)
        };
        return Some(IndentDelta::Tabs(buf_indent.tabs as isize - query_units as isize));
    }
    if query_indent.tabs > 0 && query_indent.spaces == 0 && buf_indent.tabs == 0 {
        let buf_step = if buf_indent.spaces % 4 == 0 { 4 } else { 2 };
        let equiv_query_spaces = query_indent.tabs * buf_step;
        return Some(IndentDelta::Spaces(
            buf_indent.spaces as isize - equiv_query_spaces as isize,
        ));
    }
    Some(IndentDelta::Spaces(
        buf_indent.spaces as isize - query_indent.spaces as isize,
    ))
}

fn infer_space_indent_units(spaces: usize) -> usize {
    if spaces == 0 {
        0
    } else if spaces % 4 == 0 {
        spaces / 4
    } else if spaces % 2 == 0 {
        spaces / 2
    } else {
        spaces
    }
}

fn snapshot_line_indent(snapshot: &BufferSnapshot, row: u32) -> LineIndent {
    let total_rows = snapshot.row_count();
    if row >= total_rows {
        return LineIndent::default();
    }
    let start = Point::new(row, 0);
    let end = if row + 1 < total_rows {
        Point::new(row + 1, 0)
    } else {
        snapshot.max_point()
    };
    let mut line = String::new();
    for chunk in snapshot.text_for_range(start..end) {
        line.push_str(chunk);
        if line.len() >= 128 || !line.trim_start().is_empty() {
            break;
        }
    }
    LineIndent::from_line(&line)
}

/// Reindents `new_text` using the indentation relationship observed between `snapshot` and
/// `old_text` across `line_pairs` (`(buffer_row, query_row)`).
///
/// Handles both constant-offset shifts (e.g. query at column 0 replacing a block inside an `impl`
/// indented by 8 spaces) and indent-width conversions (e.g. 2-space LLM output applied to a
/// 4-space or tab-indented file).
pub fn reindent_replacement(
    snapshot: &BufferSnapshot,
    old_text: &str,
    new_text: &str,
    line_pairs: &[(u32, u32)],
) -> (String, bool) {
    if new_text.is_empty() || line_pairs.is_empty() {
        return (new_text.to_string(), false);
    }
    let trailing_nl = new_text.ends_with('\n');
    let query_body = old_text.strip_suffix('\n').unwrap_or(old_text);
    let query_lines: Vec<&str> = query_body.split('\n').collect();

    let mut pairs_indents: Vec<(LineIndent, LineIndent)> = Vec::with_capacity(line_pairs.len());
    for &(buf_row, q_row) in line_pairs {
        let Some(&q_line) = query_lines.get(q_row as usize) else {
            continue;
        };
        let b_ind = snapshot_line_indent(snapshot, buf_row);
        let q_ind = LineIndent::from_line(q_line);
        if !b_ind.blank && !q_ind.blank {
            pairs_indents.push((b_ind, q_ind));
        }
    }
    let Some(&(base_buf, base_query)) = pairs_indents.first() else {
        return (new_text.to_string(), false);
    };

    let target_uses_tabs = pairs_indents
        .iter()
        .any(|(b, _)| b.tabs > 0 && b.spaces == 0);
    let scale = infer_indent_scale(&pairs_indents, base_buf, base_query, target_uses_tabs);
    let base_delta = compute_indent_delta(base_buf, base_query).unwrap_or(IndentDelta::Spaces(0));

    if base_delta.is_zero() && scale.is_none() && !target_uses_tabs {
        return (new_text.to_string(), false);
    }

    let body = new_text.strip_suffix('\n').unwrap_or(new_text);
    let new_lines: Vec<&str> = body.split('\n').collect();
    let mut out = String::with_capacity(new_text.len() + 32);
    let mut changed = false;

    for (idx, &line) in new_lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let ind = LineIndent::from_line(line);
        if ind.blank {
            if !line.is_empty() {
                changed = true;
            }
            continue;
        }
        let content = &line[ind.byte_len()..];
        let new_prefix = build_reindented_prefix(
            ind,
            base_buf,
            base_query,
            base_delta,
            scale,
            target_uses_tabs,
        );
        if new_prefix != &line[..ind.byte_len()] {
            changed = true;
        }
        out.push_str(&new_prefix);
        out.push_str(content);
    }
    if trailing_nl {
        out.push('\n');
    }
    (out, changed)
}

/// Detects width scaling such as 2-space query -> 4-space buffer (`Some((4, 2))`) or 4-space
/// query -> 2-space buffer (`Some((2, 4))`).
fn infer_indent_scale(
    pairs: &[(LineIndent, LineIndent)],
    base_buf: LineIndent,
    base_query: LineIndent,
    target_uses_tabs: bool,
) -> Option<(usize, usize)> {
    for &(b, q) in pairs.iter().skip(1) {
        let q_rel = if q.tabs > 0 && q.spaces == 0 {
            q.tabs.checked_sub(base_query.tabs)?
        } else {
            q.spaces.checked_sub(base_query.spaces)?
        };
        if q_rel == 0 {
            continue;
        }
        if target_uses_tabs {
            let b_rel = b.tabs.checked_sub(base_buf.tabs)?;
            if b_rel > 0 {
                return Some((b_rel, q_rel));
            }
        } else {
            let b_rel = b.spaces.checked_sub(base_buf.spaces)?;
            if b_rel > 0 && b_rel != q_rel {
                return Some((b_rel, q_rel));
            }
        }
    }
    None
}

fn build_reindented_prefix(
    line_ind: LineIndent,
    base_buf: LineIndent,
    base_query: LineIndent,
    base_delta: IndentDelta,
    scale: Option<(usize, usize)>,
    target_uses_tabs: bool,
) -> String {
    if target_uses_tabs {
        let q_units = if line_ind.tabs > 0 && line_ind.spaces == 0 {
            line_ind.tabs as isize - base_query.tabs as isize
        } else {
            let rel_spaces = line_ind.spaces as isize - base_query.spaces as isize;
            if let Some((b_num, q_den)) = scale {
                (rel_spaces * b_num as isize) / (q_den.max(1) as isize)
            } else {
                let step = if line_ind.spaces % 4 == 0 && base_query.spaces % 4 == 0 {
                    4
                } else {
                    2
                };
                rel_spaces / step
            }
        };
        let total_tabs = (base_buf.tabs as isize + q_units).max(0) as usize;
        return "\t".repeat(total_tabs);
    }

    if let Some((b_num, q_den)) = scale {
        let rel_q = line_ind.spaces as isize - base_query.spaces as isize;
        let scaled = (rel_q * b_num as isize) / (q_den.max(1) as isize);
        let total_spaces = (base_buf.spaces as isize + scaled).max(0) as usize;
        return " ".repeat(total_spaces);
    }

    match base_delta {
        IndentDelta::Spaces(delta) => {
            let cur_spaces = if line_ind.tabs > 0 && line_ind.spaces == 0 {
                line_ind.tabs * 4
            } else {
                line_ind.spaces
            };
            let total = (cur_spaces as isize + delta).max(0) as usize;
            " ".repeat(total)
        }
        IndentDelta::Tabs(delta) => {
            let total = (line_ind.tabs as isize + delta).max(0) as usize;
            "\t".repeat(total)
        }
    }
}
