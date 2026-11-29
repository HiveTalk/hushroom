//! Snapshot motion & word-object primitives backing [`super::VimState`].

use std::ops::Range;

use crate::code_buffer::{Bias, BufferSnapshot, Point};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

pub(super) fn resolve_motion(
    snap: &BufferSnapshot,
    cur: usize,
    count: u32,
    key: &str,
) -> Option<usize> {
    let pt = snap.offset_to_point(cur);
    let max_row = snap.row_count().saturating_sub(1);
    match key {
        "h" | "left" => Some(retreat_on_line(snap, cur, count)),
        "l" | "right" => Some(advance_on_line(snap, cur, count)),
        "j" | "down" => {
            let row = pt.row.saturating_add(count).min(max_row);
            let col = pt.column.min(snap.line_len(row));
            Some(snap.clip_offset(snap.point_to_offset(Point::new(row, col)), Bias::Left))
        }
        "k" | "up" => {
            let row = pt.row.saturating_sub(count);
            let col = pt.column.min(snap.line_len(row));
            Some(snap.clip_offset(snap.point_to_offset(Point::new(row, col)), Bias::Left))
        }
        "0" => Some(snap.point_to_offset(Point::new(pt.row, 0))),
        "$" => Some(snap.point_to_offset(Point::new(pt.row, snap.line_len(pt.row)))),
        "G" => Some(snap.point_to_offset(Point::new(max_row, 0))),
        "w" => Some(step_words_forward(snap, cur, count)),
        "b" => Some(step_words_backward(snap, cur, count)),
        _ => None,
    }
}

pub(super) fn advance_on_line(snap: &BufferSnapshot, cur: usize, count: u32) -> usize {
    let row = snap.offset_to_point(cur).row;
    let eol = snap.point_to_offset(Point::new(row, snap.line_len(row)));
    let seg: String = snap.text_for_range(cur..eol).collect();
    let delta: usize = seg.chars().take(count as usize).map(char::len_utf8).sum();
    (cur + delta).min(eol)
}

pub(super) fn retreat_on_line(snap: &BufferSnapshot, cur: usize, count: u32) -> usize {
    let row = snap.offset_to_point(cur).row;
    let sol = snap.point_to_offset(Point::new(row, 0));
    let seg: String = snap.text_for_range(sol..cur).collect();
    let back: usize = seg.chars().rev().take(count as usize).map(char::len_utf8).sum();
    cur.saturating_sub(back)
}

pub(super) fn linewise_range(snap: &BufferSnapshot, offset: usize, count: u32) -> Range<usize> {
    let pt = snap.offset_to_point(offset.min(snap.len()));
    let s = snap.point_to_offset(Point::new(pt.row, 0));
    let end_row = pt.row.saturating_add(count);
    let e = if end_row < snap.row_count() {
        snap.point_to_offset(Point::new(end_row, 0))
    } else {
        snap.len()
    };
    s..e
}

fn step_words_forward(snap: &BufferSnapshot, mut pos: usize, count: u32) -> usize {
    let len = snap.len();
    for _ in 0..count {
        if pos >= len {
            return len;
        }
        let end = (pos + 256).min(len);
        let win: String = snap.text_for_range(pos..end).collect();
        let mut iter = win.char_indices().peekable();
        if let Some((_, first)) = iter.next() {
            let cls = char_class(first);
            let mut rel = first.len_utf8();
            if cls != CharClass::Space {
                while let Some(&(idx, ch)) = iter.peek() {
                    if char_class(ch) != cls {
                        rel = idx;
                        break;
                    }
                    rel = idx + ch.len_utf8();
                    iter.next();
                }
            }
            while let Some(&(idx, ch)) = iter.peek() {
                if char_class(ch) != CharClass::Space {
                    rel = idx;
                    break;
                }
                rel = idx + ch.len_utf8();
                iter.next();
            }
            pos = snap.clip_offset((pos + rel).min(len), Bias::Left);
        }
    }
    pos
}

fn step_words_backward(snap: &BufferSnapshot, mut pos: usize, count: u32) -> usize {
    for _ in 0..count {
        if pos == 0 {
            return 0;
        }
        let start = snap.clip_offset(pos.saturating_sub(256), Bias::Left);
        let win: String = snap.text_for_range(start..pos).collect();
        let mut chars: Vec<(usize, char)> = win.char_indices().collect();
        while let Some(&(_, ch)) = chars.last() {
            if char_class(ch) != CharClass::Space {
                break;
            }
            chars.pop();
        }
        let Some(&(_, last_ch)) = chars.last() else {
            pos = start;
            continue;
        };
        let cls = char_class(last_ch);
        let mut rel = chars.last().expect("non-empty").0;
        for &(idx, ch) in chars.iter().rev() {
            if char_class(ch) != cls {
                break;
            }
            rel = idx;
        }
        pos = start + rel;
    }
    pos
}

pub(super) fn word_object_range(
    snap: &BufferSnapshot,
    cur: usize,
    around: bool,
) -> Option<Range<usize>> {
    if snap.is_empty() || cur >= snap.len() {
        return None;
    }
    let start = snap.clip_offset(cur.saturating_sub(128), Bias::Left);
    let end = snap.clip_offset((cur + 128).min(snap.len()), Bias::Right);
    let win: String = snap.text_for_range(start..end).collect();
    let rel_cur = cur.saturating_sub(start);
    let target_ch = win[rel_cur..].chars().next()?;
    let cls = char_class(target_ch);

    let mut s = rel_cur;
    for (idx, ch) in win[..rel_cur].char_indices().rev() {
        if char_class(ch) != cls {
            break;
        }
        s = idx;
    }
    let mut e = rel_cur;
    for (off, ch) in win[rel_cur..].char_indices() {
        if char_class(ch) != cls {
            break;
        }
        e = rel_cur + off + ch.len_utf8();
    }
    if around {
        let tail = e;
        for (off, ch) in win[tail..].char_indices() {
            if !ch.is_whitespace() || ch == '\n' {
                break;
            }
            e = tail + off + ch.len_utf8();
        }
    }
    Some((start + s)..(start + e))
}

#[cfg(test)]
mod tests {
    use super::super::vim::{VimEffect, VimMode, VimState, VimTextObject};
    use crate::code_buffer::{CodeBuffer, Point};
    use std::ops::Range;

    #[test]
    fn normal_motions_counts_line_yank_paste_undo_and_text_objects() {
        let mut buf = CodeBuffer::new("alpha beta gamma delta\nsecond line\nthird line\n");
        let mut vim = VimState::default();

        // `3w` jumps from 0 ("alpha") past "beta" and "gamma" to "delta".
        assert!(vim.handle_key("3", false, &mut buf, 0, 0..0, None).is_none());
        let Some(VimEffect::MoveCursor(delta_pos)) =
            vim.handle_key("w", false, &mut buf, 0, 0..0, None)
        else {
            panic!("expected MoveCursor");
        };
        assert_eq!(&buf.snapshot().text()[delta_pos..delta_pos + 5], "delta");

        // `ciw` deletes `"delta"` and switches to Insert mode.
        assert!(vim.handle_key("c", false, &mut buf, delta_pos, delta_pos..delta_pos, None).is_none());
        assert!(vim.handle_key("i", false, &mut buf, delta_pos, delta_pos..delta_pos, None).is_none());
        let eff = vim.handle_key("w", false, &mut buf, delta_pos, delta_pos..delta_pos, None);
        assert_eq!(vim.mode, VimMode::Insert);
        assert!(matches!(eff, Some(VimEffect::BufferEdited { .. })));
        assert!(buf.snapshot().text().starts_with("alpha beta gamma \n"));

        // `Escape` -> Normal; `u` undoes `ciw`; `Ctrl+r` redoes `ciw`.
        assert_eq!(
            vim.handle_key("escape", false, &mut buf, delta_pos, delta_pos..delta_pos, None),
            Some(VimEffect::ModeChanged(VimMode::Normal))
        );
        assert!(matches!(
            vim.handle_key("u", false, &mut buf, delta_pos, delta_pos..delta_pos, None),
            Some(VimEffect::BufferEdited { .. })
        ));
        assert!(buf.snapshot().text().starts_with("alpha beta gamma delta\n"));
        assert!(matches!(
            vim.handle_key("r", true, &mut buf, delta_pos, delta_pos..delta_pos, None),
            Some(VimEffect::BufferEdited { .. })
        ));

        // `2dd` deletes two lines; `p` pastes them back.
        let line1 = buf.snapshot().point_to_offset(Point::new(0, 0));
        assert!(vim.handle_key("2", false, &mut buf, line1, line1..line1, None).is_none());
        assert!(vim.handle_key("d", false, &mut buf, line1, line1..line1, None).is_none());
        assert!(matches!(
            vim.handle_key("d", false, &mut buf, line1, line1..line1, None),
            Some(VimEffect::BufferEdited { .. })
        ));
        assert_eq!(buf.snapshot().text(), "third line\n");
        assert!(matches!(
            vim.handle_key("p", false, &mut buf, 0, 0..0, None),
            Some(VimEffect::BufferEdited { .. })
        ));
        assert!(buf.snapshot().text().contains("second line\n"));

        // CST callback text-object (`dif`).
        let mut fn_buf = CodeBuffer::new("fn foo() { let x = 1; }\n");
        let resolver = |_off: usize, obj: VimTextObject| -> Option<Range<usize>> {
            matches!(obj, VimTextObject::InsideFunction).then_some(10..22)
        };
        assert!(vim.handle_key("d", false, &mut fn_buf, 12, 12..12, Some(&resolver)).is_none());
        assert!(vim.handle_key("i", false, &mut fn_buf, 12, 12..12, Some(&resolver)).is_none());
        assert!(matches!(
            vim.handle_key("f", false, &mut fn_buf, 12, 12..12, Some(&resolver)),
            Some(VimEffect::BufferEdited { cursor: 10 })
        ));
        assert_eq!(fn_buf.snapshot().text(), "fn foo() {}\n");
    }
}
