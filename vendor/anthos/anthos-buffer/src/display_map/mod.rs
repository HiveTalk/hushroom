//! Composable GPU-Free [`DisplayMap`] Coordinate Transform Pipeline (`anthos_buffer::display_map`).
//!
//! Modeled on Zed's `editor::display_map` (`InlayMap -> FoldMap -> TabMap -> WrapMap -> BlockMap`),
//! transforming raw [`CodeBuffer`](crate::CodeBuffer) rows and [`Point`] coordinates into visual
//! [`DisplayRowItem`] rows with exact bidirectional `BufferPoint <-> DisplayPoint` mapping.

pub mod layers;

use crate::code_buffer::{BufferSnapshot, Point};

pub use layers::{
    BlockPlacement, CustomBlockKind, CustomBlockSpec, FoldMap, FoldRange, InlayHintSpec, InlayKind,
    InlayMap, TabMap,
};

/// Visual `(row, column)` coordinate after applying inlays, folds, tabs, soft wraps, and custom blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayPoint {
    pub row: u32,
    pub column: u32,
}

impl DisplayPoint {
    pub const fn new(row: u32, column: u32) -> Self {
        Self { row, column }
    }
}

/// Soft-wrap configuration layer (`WrapMap`).
#[derive(Clone, Copy, Debug, Default)]
pub struct WrapMap {
    pub wrap_width_cols: Option<u32>,
}

impl WrapMap {
    pub fn visual_chunks<'a>(&self, expanded_line: &'a str) -> Vec<&'a str> {
        let Some(width) = self.wrap_width_cols.filter(|&w| w >= 8) else {
            return vec![expanded_line];
        };
        if expanded_line.is_empty() {
            return vec![""];
        }
        let max_c = width as usize;
        let mut chunks = Vec::new();
        let mut chunk_start = 0usize;
        let mut count = 0usize;
        for (byte_idx, _) in expanded_line.char_indices() {
            if count == max_c {
                chunks.push(&expanded_line[chunk_start..byte_idx]);
                chunk_start = byte_idx;
                count = 0;
            }
            count += 1;
        }
        if chunk_start < expanded_line.len() {
            chunks.push(&expanded_line[chunk_start..]);
        }
        chunks
    }
}

/// Projected item for a single visual row in [`DisplaySnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayRowItem {
    BufferLine {
        buffer_row: u32,
        wrap_subrow: u32,
        rendered_text: String,
        folded_placeholder: Option<String>,
    },
    CustomBlock(CustomBlockSpec),
}

/// Immutable projected snapshot of [`DisplayMap`] over a [`BufferSnapshot`].
#[derive(Clone, Debug)]
pub struct DisplaySnapshot {
    rows: Vec<DisplayRowItem>,
    buffer_row_to_first_display: Vec<Option<u32>>,
}

impl DisplaySnapshot {
    pub fn display_row_count(&self) -> u32 {
        self.rows.len() as u32
    }

    pub fn row_item(&self, display_row: u32) -> Option<&DisplayRowItem> {
        self.rows.get(display_row as usize)
    }

    pub fn rows(&self) -> &[DisplayRowItem] {
        &self.rows
    }

    pub fn first_display_row_for_buffer_row(&self, buf_row: u32) -> Option<u32> {
        self.buffer_row_to_first_display
            .get(buf_row as usize)
            .copied()
            .flatten()
    }
}

/// Composable 5-layer display pipeline (`InlayMap -> FoldMap -> TabMap -> WrapMap -> BlockMap`).
#[derive(Clone, Debug, Default)]
pub struct DisplayMap {
    pub inlay_map: InlayMap,
    pub fold_map: FoldMap,
    pub tab_map: TabMap,
    pub wrap_map: WrapMap,
    blocks: Vec<CustomBlockSpec>,
    next_block_id: u64,
}

impl DisplayMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_block(
        &mut self,
        placement: BlockPlacement,
        height_rows: u32,
        kind: CustomBlockKind,
        content: impl Into<String>,
    ) -> u64 {
        self.next_block_id += 1;
        let id = self.next_block_id;
        self.blocks.push(CustomBlockSpec {
            id,
            placement,
            height_rows: height_rows.max(1),
            kind,
            content: content.into(),
        });
        id
    }

    pub fn blocks(&self) -> &[CustomBlockSpec] {
        &self.blocks
    }

    pub fn remove_block(&mut self, id: u64) -> bool {
        let before = self.blocks.len();
        self.blocks.retain(|b| b.id != id);
        self.blocks.len() != before
    }

    pub fn clear_blocks_of_kind(&mut self, kind: CustomBlockKind) {
        self.blocks.retain(|b| b.kind != kind);
    }

    /// Projects `buf_snap` through all 5 layers (`Inlay -> Fold -> Tab -> Wrap -> Block`).
    pub fn snapshot(&self, buf_snap: &BufferSnapshot) -> DisplaySnapshot {
        let raw_text = buf_snap.text();
        let raw_lines: Vec<&str> = if raw_text.is_empty() {
            vec![""]
        } else {
            raw_text.split('\n').collect()
        };
        let total_buf_rows = raw_lines.len();
        let mut rows = Vec::with_capacity(total_buf_rows + self.blocks.len());
        let mut buffer_row_to_first_display = vec![None; total_buf_rows];

        for (r_idx, &raw_line) in raw_lines.iter().enumerate() {
            let buf_row = r_idx as u32;
            if self.fold_map.is_row_hidden(buf_row) {
                continue;
            }
            for blk in &self.blocks {
                if blk.placement == BlockPlacement::AboveRow(buf_row) {
                    for _ in 0..blk.height_rows {
                        rows.push(DisplayRowItem::CustomBlock(blk.clone()));
                    }
                }
            }
            buffer_row_to_first_display[r_idx] = Some(rows.len() as u32);

            let inlaid = self.inlay_map.render_line(buf_row, raw_line);
            let expanded = self.tab_map.expand_tabs(&inlaid);
            let folded_placeholder = self
                .fold_map
                .fold_at_header(buf_row)
                .map(|f| f.placeholder.clone());
            let chunks = self.wrap_map.visual_chunks(&expanded);
            let last_chunk_idx = chunks.len().saturating_sub(1);

            for (sub, chunk) in chunks.into_iter().enumerate() {
                let mut text = chunk.to_string();
                let ph = if sub == last_chunk_idx {
                    if let Some(p) = &folded_placeholder {
                        text.push_str(p);
                    }
                    folded_placeholder.clone()
                } else {
                    None
                };
                rows.push(DisplayRowItem::BufferLine {
                    buffer_row: buf_row,
                    wrap_subrow: sub as u32,
                    rendered_text: text,
                    folded_placeholder: ph,
                });
            }

            for blk in &self.blocks {
                if blk.placement == BlockPlacement::BelowRow(buf_row) {
                    for _ in 0..blk.height_rows {
                        rows.push(DisplayRowItem::CustomBlock(blk.clone()));
                    }
                }
            }
        }

        DisplaySnapshot {
            rows,
            buffer_row_to_first_display,
        }
    }

    pub fn buffer_point_to_display_point(
        &self,
        buf_pt: Point,
        buf_snap: &BufferSnapshot,
    ) -> DisplayPoint {
        let ds = self.snapshot(buf_snap);
        let visible_buf_row = if self.fold_map.is_row_hidden(buf_pt.row) {
            let fold_r = self.fold_map.to_fold_row(buf_pt.row);
            self.fold_map.to_buffer_row(fold_r)
        } else {
            buf_pt.row
        };
        let base_disp_row = ds
            .first_display_row_for_buffer_row(visible_buf_row)
            .unwrap_or(0);
        let inlay_pt = self
            .inlay_map
            .to_inlay_point(Point::new(visible_buf_row, buf_pt.column));

        if let Some(w) = self.wrap_map.wrap_width_cols.filter(|&w| w >= 8) {
            DisplayPoint::new(base_disp_row + (inlay_pt.column / w), inlay_pt.column % w)
        } else {
            DisplayPoint::new(base_disp_row, inlay_pt.column)
        }
    }

    pub fn display_point_to_buffer_point(
        &self,
        disp_pt: DisplayPoint,
        buf_snap: &BufferSnapshot,
    ) -> Point {
        let ds = self.snapshot(buf_snap);
        if ds.rows.is_empty() {
            return Point::new(0, 0);
        }
        let clamped_row = (disp_pt.row as usize).min(ds.rows.len() - 1);
        for probe in (0..=clamped_row).rev() {
            if let DisplayRowItem::BufferLine {
                buffer_row,
                wrap_subrow,
                ..
            } = &ds.rows[probe]
            {
                let wrap_offset = self
                    .wrap_map
                    .wrap_width_cols
                    .filter(|&w| w >= 8)
                    .map_or(0, |w| wrap_subrow * w);
                let inlay_col = wrap_offset + disp_pt.column;
                return self
                    .inlay_map
                    .to_buffer_point(Point::new(*buffer_row, inlay_col));
            }
        }
        Point::new(0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_buffer::CodeBuffer;

    #[test]
    fn display_map_composes_inlays_folds_soft_wraps_and_custom_blocks_bidirectionally() {
        let src = "fn alpha(x) {\n    let a = x + 1;\n    a\n}\nfn beta() {\n    42\n}";
        let buf = CodeBuffer::new(src);
        let snap = buf.snapshot();

        let mut dm = DisplayMap::new();
        dm.inlay_map.set_inlays(vec![InlayHintSpec {
            point: Point::new(0, 10),
            label: ": i32".into(),
            kind: InlayKind::Type,
            padding_left: false,
            padding_right: false,
        }]);
        assert!(dm.fold_map.fold(0, 3, " { … }"));
        let blk_id = dm.insert_block(
            BlockPlacement::AboveRow(4),
            1,
            CustomBlockKind::DiffHunkReview,
            "@@ -5,2 +5,2 @@",
        );

        let ds = dm.snapshot(&snap);
        assert_eq!(ds.display_row_count(), 5);
        match ds.row_item(0).unwrap() {
            DisplayRowItem::BufferLine { rendered_text, .. } => {
                assert_eq!(rendered_text, "fn alpha(x: i32) { { … }");
            }
            _ => panic!("expected BufferLine at display row 0"),
        }
        assert!(matches!(ds.row_item(1), Some(DisplayRowItem::CustomBlock(_))));

        let after_x = Point::new(0, 11);
        let disp_pt = dm.buffer_point_to_display_point(after_x, &snap);
        assert_eq!(disp_pt, DisplayPoint::new(0, 16));
        assert_eq!(dm.display_point_to_buffer_point(disp_pt, &snap), after_x);

        let beta_pt = Point::new(4, 3);
        let beta_disp = dm.buffer_point_to_display_point(beta_pt, &snap);
        assert_eq!(beta_disp, DisplayPoint::new(2, 3));
        assert_eq!(dm.display_point_to_buffer_point(beta_disp, &snap), beta_pt);
        assert!(dm.remove_block(blk_id));
    }
}
