//! Individual Transform Layers (`InlayMap`, `FoldMap`, `TabMap`, `BlockMap`)
//! for the GPU-free [`DisplayMap`](super::DisplayMap) pipeline (`anthos_buffer::display_map::layers`).

use std::collections::BTreeMap;

use crate::code_buffer::Point;

/// Semantic category of an inline non-mutating [`InlayHintSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InlayKind {
    Type,
    Parameter,
    EditPredictionGhost,
}

/// Zero-mutation inline text annotation injected at a buffer [`Point`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHintSpec {
    pub point: Point,
    pub label: String,
    pub kind: InlayKind,
    pub padding_left: bool,
    pub padding_right: bool,
}

impl InlayHintSpec {
    pub fn rendered_text(&self) -> String {
        let mut s = String::with_capacity(self.label.len() + 2);
        if self.padding_left {
            s.push(' ');
        }
        s.push_str(&self.label);
        if self.padding_right {
            s.push(' ');
        }
        s
    }

    pub fn rendered_byte_len(&self) -> u32 {
        self.rendered_text().len() as u32
    }
}

/// Layer 1: Injects virtual inline hints (`: Type`, `param:`, ghost text) without mutating [`CodeBuffer`](crate::CodeBuffer).
#[derive(Clone, Debug, Default)]
pub struct InlayMap {
    by_row: BTreeMap<u32, Vec<InlayHintSpec>>,
}

impl InlayMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_inlays(&mut self, mut specs: Vec<InlayHintSpec>) {
        self.by_row.clear();
        specs.sort_by_key(|s| (s.point.row, s.point.column));
        for spec in specs {
            self.by_row.entry(spec.point.row).or_default().push(spec);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.by_row.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_row.values().map(Vec::len).sum()
    }

    pub fn inlays_for_row(&self, row: u32) -> &[InlayHintSpec] {
        self.by_row.get(&row).map_or(&[], Vec::as_slice)
    }

    pub fn to_inlay_point(&self, buf_pt: Point) -> Point {
        let mut extra_cols = 0u32;
        for hint in self.inlays_for_row(buf_pt.row) {
            if hint.point.column <= buf_pt.column {
                extra_cols += hint.rendered_byte_len();
            } else {
                break;
            }
        }
        Point::new(buf_pt.row, buf_pt.column + extra_cols)
    }

    pub fn to_buffer_point(&self, inlay_pt: Point) -> Point {
        let mut shifted = 0u32;
        for hint in self.inlays_for_row(inlay_pt.row) {
            let inlay_start = hint.point.column + shifted;
            let len = hint.rendered_byte_len();
            if inlay_pt.column < inlay_start {
                break;
            }
            if inlay_pt.column < inlay_start + len {
                return Point::new(inlay_pt.row, hint.point.column);
            }
            shifted += len;
        }
        Point::new(inlay_pt.row, inlay_pt.column.saturating_sub(shifted))
    }

    pub fn render_line(&self, row: u32, raw_line: &str) -> String {
        let hints = self.inlays_for_row(row);
        if hints.is_empty() {
            return raw_line.to_string();
        }
        let mut out = String::with_capacity(raw_line.len() + hints.len() * 8);
        let mut cursor = 0usize;
        for h in hints {
            let safe_target = floor_char_boundary_str(raw_line, h.point.column as usize);
            if safe_target > cursor {
                out.push_str(&raw_line[cursor..safe_target]);
                cursor = safe_target;
            }
            out.push_str(&h.rendered_text());
        }
        if cursor < raw_line.len() {
            out.push_str(&raw_line[cursor..]);
        }
        out
    }
}

fn floor_char_boundary_str(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Collapsed multi-line CST region (`start_row..=end_row`, where `start_row` stays visible with `placeholder`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub start_row: u32,
    pub end_row: u32,
    pub placeholder: String,
}

/// Layer 2: Tracks collapsed code blocks (`start_row..=end_row`) and translates `BufferRow <-> FoldRow`.
#[derive(Clone, Debug, Default)]
pub struct FoldMap {
    folds: BTreeMap<u32, FoldRange>,
}

impl FoldMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.folds.is_empty()
    }

    pub fn len(&self) -> usize {
        self.folds.len()
    }

    pub fn hidden_row_count(&self) -> u32 {
        self.folds.values().map(|f| f.end_row - f.start_row).sum()
    }

    pub fn fold(&mut self, start_row: u32, end_row: u32, placeholder: impl Into<String>) -> bool {
        if end_row <= start_row {
            return false;
        }
        let overlaps: Vec<u32> = self
            .folds
            .iter()
            .filter(|(_, f)| !(f.end_row < start_row || f.start_row > end_row))
            .map(|(&k, _)| k)
            .collect();
        for k in overlaps {
            self.folds.remove(&k);
        }
        self.folds.insert(
            start_row,
            FoldRange {
                start_row,
                end_row,
                placeholder: placeholder.into(),
            },
        );
        true
    }

    pub fn unfold(&mut self, start_row: u32) -> bool {
        self.folds.remove(&start_row).is_some()
    }

    pub fn toggle_fold(&mut self, start_row: u32, end_row: u32) -> bool {
        if self.folds.contains_key(&start_row) {
            self.unfold(start_row);
            false
        } else {
            self.fold(start_row, end_row, " { … }")
        }
    }

    pub fn fold_at_header(&self, start_row: u32) -> Option<&FoldRange> {
        self.folds.get(&start_row)
    }

    pub fn is_row_hidden(&self, buf_row: u32) -> bool {
        self.folds
            .range(..buf_row)
            .next_back()
            .is_some_and(|(_, f)| buf_row > f.start_row && buf_row <= f.end_row)
    }

    pub fn to_fold_row(&self, buf_row: u32) -> u32 {
        let mut hidden_before = 0u32;
        for (_, f) in self.folds.range(..=buf_row) {
            if buf_row > f.end_row {
                hidden_before += f.end_row - f.start_row;
            } else if buf_row > f.start_row {
                hidden_before += buf_row - f.start_row;
            }
        }
        buf_row.saturating_sub(hidden_before)
    }

    pub fn to_buffer_row(&self, fold_row: u32) -> u32 {
        let mut buf_row = fold_row;
        for f in self.folds.values() {
            if f.start_row < buf_row {
                buf_row += f.end_row - f.start_row;
            } else {
                break;
            }
        }
        buf_row
    }
}

/// Layer 3: Hard-tab (`\t`) column expansion (`tab_size` spaces per tab stop).
#[derive(Clone, Copy, Debug)]
pub struct TabMap {
    pub tab_size: u32,
}

impl Default for TabMap {
    fn default() -> Self {
        Self { tab_size: 4 }
    }
}

impl TabMap {
    pub fn expand_tabs(&self, line: &str) -> String {
        if !line.contains('\t') {
            return line.to_string();
        }
        let ts = self.tab_size.max(1) as usize;
        let mut out = String::with_capacity(line.len() + 8);
        let mut col = 0usize;
        for ch in line.chars() {
            if ch == '\t' {
                let spaces = ts - (col % ts);
                for _ in 0..spaces {
                    out.push(' ');
                }
                col += spaces;
            } else {
                out.push(ch);
                col += 1;
            }
        }
        out
    }
}

/// Placement of a custom inter-line widget block inside [`DisplayMap`](super::DisplayMap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockPlacement {
    AboveRow(u32),
    BelowRow(u32),
}

/// Semantic kind of custom inter-line block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomBlockKind {
    DiffHunkReview,
    DiagnosticLens,
    StickyHeader,
    EditPrediction,
}

/// Specification of a custom block injected between buffer rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomBlockSpec {
    pub id: u64,
    pub placement: BlockPlacement,
    pub height_rows: u32,
    pub kind: CustomBlockKind,
    pub content: String,
}
