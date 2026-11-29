//! Pure-data 2D Grid / Bento compaction algebra for responsive multiplatform layouts.

use serde::{Deserialize, Serialize};

/// Input cell description for [`pack_responsive_bento`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridItemSpec {
    pub id: String,
    pub col_span: u16,
    pub row_span: u16,
}

impl GridItemSpec {
    pub fn new(id: impl Into<String>, col_span: u16, row_span: u16) -> Self {
        Self { id: id.into(), col_span: col_span.max(1), row_span: row_span.max(1) }
    }
}

/// Placed cell coordinate in a compacted `columns`-wide responsive grid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedGridCell {
    pub id: String,
    pub col: u16,
    pub row: u16,
    pub col_span: u16,
    pub row_span: u16,
}

/// Returns `true` when two placed grid rectangles intersect.
pub fn cells_overlap(a: &PlacedGridCell, b: &PlacedGridCell) -> bool {
    let a_x2 = a.col + a.col_span;
    let b_x2 = b.col + b.col_span;
    let a_y2 = a.row + a.row_span;
    let b_y2 = b.row + b.row_span;
    a.col < b_x2 && b.col < a_x2 && a.row < b_y2 && b.row < a_y2
}

/// Deterministically packs `items` row-major into `columns` without overlaps,
/// clamping item `col_span` so narrow mobile viewports never overflow horizontally.
pub fn pack_responsive_bento(items: &[GridItemSpec], columns: u16) -> (Vec<PlacedGridCell>, u16) {
    let cols = columns.max(1) as usize;
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut placed = Vec::with_capacity(items.len());
    let mut total_rows: u16 = 0;

    for item in items {
        let w = (item.col_span.max(1) as usize).min(cols);
        let h = item.row_span.max(1) as usize;

        let mut row = 0usize;
        let (placed_col, placed_row) = 'outer: loop {
            while occupied.len() < row + h {
                occupied.push(vec![false; cols]);
            }
            for col in 0..=(cols - w) {
                let mut free = true;
                for dy in 0..h {
                    for dx in 0..w {
                        if occupied[row + dy][col + dx] {
                            free = false;
                            break;
                        }
                    }
                    if !free {
                        break;
                    }
                }
                if free {
                    for dy in 0..h {
                        for dx in 0..w {
                            occupied[row + dy][col + dx] = true;
                        }
                    }
                    break 'outer (col as u16, row as u16);
                }
            }
            row += 1;
        };

        total_rows = total_rows.max(placed_row + h as u16);
        placed.push(PlacedGridCell {
            id: item.id.clone(),
            col: placed_col,
            row: placed_row,
            col_span: w as u16,
            row_span: h as u16,
        });
    }

    (placed, total_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_no_overlaps_and_in_bounds(placed: &[PlacedGridCell], cols: u16) {
        for (i, a) in placed.iter().enumerate() {
            assert!(a.col + a.col_span <= cols, "{} escaped {cols} columns", a.id);
            for b in &placed[(i + 1)..] {
                assert!(!cells_overlap(a, b), "{} overlapped {}", a.id, b.id);
            }
        }
    }

    #[test]
    fn packs_zero_overlap_across_desktop_foldable_and_phone_columns() {
        let items = vec![
            GridItemSpec::new("hero", 8, 2),
            GridItemSpec::new("kpi-a", 4, 1),
            GridItemSpec::new("kpi-b", 4, 1),
            GridItemSpec::new("chart", 6, 2),
            GridItemSpec::new("feed", 6, 2),
        ];

        let (desktop, d_rows) = pack_responsive_bento(&items, 12);
        assert_eq!(d_rows, 4);
        assert_no_overlaps_and_in_bounds(&desktop, 12);

        let (fold, f_rows) = pack_responsive_bento(&items, 6);
        assert!(f_rows >= 4);
        assert_no_overlaps_and_in_bounds(&fold, 6);

        let (phone, p_rows) = pack_responsive_bento(&items, 1);
        assert_eq!(p_rows, 8);
        assert_no_overlaps_and_in_bounds(&phone, 1);
    }
}
