//! GPU-free Modal [`VimState`] State Machine (`anthos_buffer::vim`).
//!
//! Operates purely on [`CodeBuffer`] / [`BufferSnapshot`] and an optional caller-supplied CST
//! text-object callback so `anthos-buffer` stays decoupled from both `gpui` and `anthos-syntax`.

use std::ops::Range;

use crate::code_buffer::{Bias, BufferSnapshot, CodeBuffer, Point};
use crate::vim_motions::{advance_on_line, linewise_range, resolve_motion, word_object_range};

/// Modal Vim editing state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl VimMode {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::VisualLine => "V-LINE",
        }
    }
}

/// Pending single-keystroke operator (`d`, `c`, `y`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimOperator {
    Delete,
    Change,
    Yank,
}

/// Text-object targets (`if`/`af`, `ic`/`ac`, `i(`/`)`, `i{`/`b`, `iw`/`aw`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimTextObject {
    AroundFunction,
    InsideFunction,
    AroundClass,
    InsideClass,
    AroundCall,
    InsideCall,
    AroundBlock,
    InsideBlock,
    InnerWord,
    AroundWord,
}

/// Deterministic effect emitted by [`VimState::handle_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimEffect {
    MoveCursor(usize),
    SetSelection { range: Range<usize>, reversed: bool },
    ModeChanged(VimMode),
    BufferEdited { cursor: usize },
    Yanked(String),
}

/// Pure modal Vim key-sequence reducer over [`CodeBuffer`].
#[derive(Clone, Debug, Default)]
pub struct VimState {
    pub mode: VimMode,
    pub pending_count: Option<u32>,
    pub pending_op: Option<VimOperator>,
    pub pending_prefix: Option<char>,
    pub register: String,
    pub visual_anchor: usize,
}

impl VimState {
    pub fn clear_pending(&mut self) {
        self.pending_count = None;
        self.pending_op = None;
        self.pending_prefix = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_key(
        &mut self,
        key: &str,
        ctrl: bool,
        buf: &mut CodeBuffer,
        cursor_offset: usize,
        selected_range: Range<usize>,
        resolve_text_object: Option<&dyn Fn(usize, VimTextObject) -> Option<Range<usize>>>,
    ) -> Option<VimEffect> {
        if key == "escape" {
            self.clear_pending();
            self.mode = VimMode::Normal;
            return Some(VimEffect::ModeChanged(VimMode::Normal));
        }
        if self.mode == VimMode::Insert {
            return None;
        }
        if ctrl {
            if key.eq_ignore_ascii_case("r") && self.mode == VimMode::Normal {
                self.clear_pending();
                let cursor = buf.redo_with_cursor().unwrap_or(cursor_offset);
                return Some(VimEffect::BufferEdited { cursor });
            }
            return None;
        }

        let snap = buf.snapshot();
        let cur = snap.clip_offset(cursor_offset.min(snap.len()), Bias::Left);

        if let Some(prefix) = self.pending_prefix {
            self.pending_prefix = None;
            if prefix == 'i' || prefix == 'a' {
                return self.finish_text_object(prefix, key, buf, &snap, cur, resolve_text_object);
            }
            if prefix == 'g' && key == "g" {
                let row = self.take_count(1).saturating_sub(1).min(snap.row_count().saturating_sub(1));
                let target = snap.point_to_offset(Point::new(row, 0));
                return self.apply_motion_or_op(buf, &snap, cur, target);
            }
            self.clear_pending();
            return None;
        }

        if self.pending_op.is_none() && self.mode == VimMode::Normal && key == "u" {
            self.pending_count = None;
            return Some(VimEffect::BufferEdited {
                cursor: buf.undo_with_cursor().unwrap_or(cur),
            });
        }

        if let Some(d) = parse_count_digit(key, self.pending_count.is_some()) {
            let next = self.pending_count.unwrap_or(0).saturating_mul(10).saturating_add(d).min(9999);
            self.pending_count = Some(next);
            return None;
        }

        if let Some(op) = self.pending_op {
            return self.handle_operator_tail(op, key, buf, &snap, cur);
        }
        if matches!(self.mode, VimMode::Visual | VimMode::VisualLine) {
            return self.handle_visual_key(key, buf, &snap, cur, selected_range);
        }

        self.handle_normal_key(key, buf, &snap, cur)
    }

    fn handle_normal_key(
        &mut self,
        key: &str,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        cur: usize,
    ) -> Option<VimEffect> {
        match key {
            "d" => { self.pending_op = Some(VimOperator::Delete); None }
            "c" => { self.pending_op = Some(VimOperator::Change); None }
            "y" => { self.pending_op = Some(VimOperator::Yank); None }
            "g" => { self.pending_prefix = Some('g'); None }
            "i" => {
                self.pending_count = None;
                self.mode = VimMode::Insert;
                Some(VimEffect::ModeChanged(VimMode::Insert))
            }
            "a" => {
                self.pending_count = None;
                self.mode = VimMode::Insert;
                Some(VimEffect::MoveCursor(advance_on_line(snap, cur, 1)))
            }
            "o" => {
                self.pending_count = None;
                let row = snap.offset_to_point(cur).row;
                let eol = snap.point_to_offset(Point::new(row, snap.line_len(row)));
                buf.edit_transactional([(eol..eol, "\n")]);
                self.mode = VimMode::Insert;
                Some(VimEffect::BufferEdited { cursor: eol + 1 })
            }
            "O" => {
                self.pending_count = None;
                let sol = snap.point_to_offset(Point::new(snap.offset_to_point(cur).row, 0));
                buf.edit_transactional([(sol..sol, "\n")]);
                self.mode = VimMode::Insert;
                Some(VimEffect::BufferEdited { cursor: sol })
            }
            "v" => {
                self.pending_count = None;
                self.mode = VimMode::Visual;
                self.visual_anchor = cur;
                Some(VimEffect::SetSelection { range: cur..advance_on_line(snap, cur, 1), reversed: false })
            }
            "V" => {
                self.pending_count = None;
                self.mode = VimMode::VisualLine;
                let r = linewise_range(snap, cur, 1);
                self.visual_anchor = r.start;
                Some(VimEffect::SetSelection { range: r, reversed: false })
            }
            "x" => {
                let end = advance_on_line(snap, cur, self.take_count(1));
                (end > cur).then(|| {
                    self.register = snap.text_for_range(cur..end).collect();
                    buf.edit_transactional([(cur..end, "")]);
                    VimEffect::BufferEdited { cursor: cur.min(buf.len()) }
                })
            }
            "p" => {
                let _ = self.take_count(1);
                if self.register.is_empty() {
                    return None;
                }
                let txt = self.register.clone();
                let at = if txt.ends_with('\n') {
                    linewise_range(snap, cur, 1).end
                } else {
                    advance_on_line(snap, cur, 1)
                };
                let new_cur = at + txt.len();
                buf.edit_transactional([(at..at, txt)]);
                Some(VimEffect::BufferEdited { cursor: new_cur })
            }
            _ => resolve_motion(snap, cur, self.take_count(1), key).map(VimEffect::MoveCursor),
        }
    }

    fn take_count(&mut self, default: u32) -> u32 {
        self.pending_count.take().unwrap_or(default).max(1)
    }

    fn handle_operator_tail(
        &mut self,
        op: VimOperator,
        key: &str,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        cur: usize,
    ) -> Option<VimEffect> {
        if key == "i" || key == "a" || key == "g" {
            self.pending_prefix = key.chars().next();
            return None;
        }
        let same = matches!(
            (op, key),
            (VimOperator::Delete, "d") | (VimOperator::Change, "c") | (VimOperator::Yank, "y")
        );
        let range = if same {
            linewise_range(snap, cur, self.take_count(1))
        } else {
            let count = self.take_count(1);
            let Some(target) = resolve_motion(snap, cur, count, key) else {
                self.clear_pending();
                return None;
            };
            cur.min(target)..cur.max(target)
        };
        self.pending_op = None;
        self.apply_operator_range(op, buf, snap, range)
    }

    fn finish_text_object(
        &mut self,
        prefix: char,
        key: &str,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        cur: usize,
        resolve_text_object: Option<&dyn Fn(usize, VimTextObject) -> Option<Range<usize>>>,
    ) -> Option<VimEffect> {
        let _ = self.take_count(1);
        let op = self.pending_op.take();
        let around = prefix == 'a';
        let obj = match key {
            "f" => if around { VimTextObject::AroundFunction } else { VimTextObject::InsideFunction },
            "c" => if around { VimTextObject::AroundClass } else { VimTextObject::InsideClass },
            "(" | ")" => if around { VimTextObject::AroundCall } else { VimTextObject::InsideCall },
            "{" | "}" | "b" => if around { VimTextObject::AroundBlock } else { VimTextObject::InsideBlock },
            "w" => if around { VimTextObject::AroundWord } else { VimTextObject::InnerWord },
            _ => return None,
        };
        let range = match obj {
            VimTextObject::InnerWord | VimTextObject::AroundWord => word_object_range(snap, cur, around),
            other => resolve_text_object.and_then(|f| f(cur, other)),
        }?;
        if let Some(op) = op {
            return self.apply_operator_range(op, buf, snap, range);
        }
        self.visual_anchor = range.start;
        Some(VimEffect::SetSelection { range, reversed: false })
    }

    fn handle_visual_key(
        &mut self,
        key: &str,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        cur: usize,
        selected_range: Range<usize>,
    ) -> Option<VimEffect> {
        if key == "i" || key == "a" || key == "g" {
            self.pending_prefix = key.chars().next();
            return None;
        }
        let op = match key {
            "d" => Some(VimOperator::Delete),
            "c" => Some(VimOperator::Change),
            "y" => Some(VimOperator::Yank),
            _ => None,
        };
        if let Some(op) = op {
            let _ = self.take_count(1);
            let range = if !selected_range.is_empty() {
                selected_range
            } else {
                let s = self.visual_anchor.min(cur);
                let e = advance_on_line(snap, self.visual_anchor.max(cur), 1).max(self.visual_anchor.max(cur));
                s..e
            };
            return self.apply_operator_range(op, buf, snap, range);
        }
        let count = self.take_count(1);
        let target = resolve_motion(snap, cur, count, key)?;
        self.apply_motion_or_op(buf, snap, cur, target)
    }

    fn apply_motion_or_op(
        &mut self,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        cur: usize,
        target: usize,
    ) -> Option<VimEffect> {
        if let Some(op) = self.pending_op.take() {
            return self.apply_operator_range(op, buf, snap, cur.min(target)..cur.max(target));
        }
        if self.mode == VimMode::Visual {
            return Some(VimEffect::SetSelection {
                range: self.visual_anchor.min(target)..self.visual_anchor.max(target),
                reversed: target < self.visual_anchor,
            });
        }
        if self.mode == VimMode::VisualLine {
            let s = linewise_range(snap, self.visual_anchor.min(target), 1).start;
            let e = linewise_range(snap, self.visual_anchor.max(target), 1).end;
            return Some(VimEffect::SetSelection {
                range: s..e,
                reversed: target < self.visual_anchor,
            });
        }
        Some(VimEffect::MoveCursor(target))
    }

    fn apply_operator_range(
        &mut self,
        op: VimOperator,
        buf: &mut CodeBuffer,
        snap: &BufferSnapshot,
        range: Range<usize>,
    ) -> Option<VimEffect> {
        let s = range.start.min(snap.len());
        let e = range.end.min(snap.len()).max(s);
        let text: String = snap.text_for_range(s..e).collect();
        self.register = text.clone();
        match op {
            VimOperator::Yank => {
                self.mode = VimMode::Normal;
                Some(VimEffect::Yanked(text))
            }
            VimOperator::Delete => {
                if e > s {
                    buf.edit_transactional([(s..e, "")]);
                }
                self.mode = VimMode::Normal;
                Some(VimEffect::BufferEdited { cursor: s.min(buf.len()) })
            }
            VimOperator::Change => {
                if e > s {
                    buf.edit_transactional([(s..e, "")]);
                }
                self.mode = VimMode::Insert;
                Some(VimEffect::BufferEdited { cursor: s.min(buf.len()) })
            }
        }
    }
}

fn parse_count_digit(key: &str, allow_zero: bool) -> Option<u32> {
    let ch = key.chars().next().filter(|_| key.len() == 1)?;
    if matches!(ch, '1'..='9') || (allow_zero && ch == '0') {
        ch.to_digit(10)
    } else {
        None
    }
}
