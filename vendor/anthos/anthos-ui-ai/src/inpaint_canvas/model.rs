use gpui::{Bounds, Pixels, Point};

/// Active painting tool on [`InpaintCanvas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InpaintTool {
    #[default]
    Brush,
    Eraser,
}

/// A single normalized brush or eraser stroke on an [`InpaintCanvas`].
#[derive(Clone, Debug, PartialEq)]
pub struct MaskStroke {
    pub points_norm: Vec<(f32, f32)>,
    pub radius_norm: f32,
    pub erase: bool,
}

impl MaskStroke {
    pub fn new(radius_norm: f32, erase: bool) -> Self {
        Self {
            points_norm: Vec::new(),
            radius_norm: radius_norm.clamp(0.01, 0.25),
            erase,
        }
    }

    pub fn with_points(
        points: impl IntoIterator<Item = (f32, f32)>,
        radius_norm: f32,
        erase: bool,
    ) -> Self {
        let mut stroke = Self::new(radius_norm, erase);
        for (x, y) in points {
            stroke.push_point(x, y);
        }
        stroke
    }

    /// Append a clamped normalized point, skipping micro-jitter duplicates (`< 0.004`).
    pub fn push_point(&mut self, x: f32, y: f32) {
        let cx = x.clamp(0.0, 1.0);
        let cy = y.clamp(0.0, 1.0);
        if let Some(&(lx, ly)) = self.points_norm.last() {
            let dx = cx - lx;
            let dy = cy - ly;
            if dx * dx + dy * dy < 0.000_016 {
                return;
            }
        }
        self.points_norm.push((cx, cy));
    }
}

/// Persistent interactive state for [`InpaintCanvas`].
#[derive(Clone, Debug)]
pub struct InpaintMaskState {
    pub strokes: Vec<MaskStroke>,
    pub tool: InpaintTool,
    pub brush_radius_norm: f32,
    pub show_mask: bool,
    pub hover_norm: Option<(f32, f32)>,
}

impl Default for InpaintMaskState {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            tool: InpaintTool::Brush,
            brush_radius_norm: 0.055,
            show_mask: true,
            hover_norm: None,
        }
    }
}

impl InpaintMaskState {
    pub fn seeded_demo() -> Self {
        Self {
            strokes: vec![MaskStroke::with_points(
                [
                    (0.32, 0.44),
                    (0.38, 0.41),
                    (0.45, 0.40),
                    (0.53, 0.42),
                    (0.60, 0.45),
                ],
                0.06,
                false,
            )],
            ..Self::default()
        }
    }

    pub fn begin_stroke(&mut self, x: f32, y: f32) {
        let mut s = MaskStroke::new(self.brush_radius_norm, self.tool == InpaintTool::Eraser);
        s.push_point(x, y);
        self.strokes.push(s);
    }

    pub fn extend_stroke(&mut self, x: f32, y: f32) {
        if let Some(last) = self.strokes.last_mut() {
            last.push_point(x, y);
        } else {
            self.begin_stroke(x, y);
        }
    }

    pub fn undo(&mut self) -> bool {
        self.strokes.pop().is_some()
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
    }

    /// Estimate masked area percentage (`0.0..=100.0`) on a `24x16` coarse raster grid.
    pub fn coverage_percent(&self) -> f32 {
        estimate_mask_coverage(&self.strokes, 24, 16)
    }
}

fn dist_sq_to_segment(px_n: f32, py_n: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px_n - ax;
    let wy = py_n - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq <= 1e-6 {
        0.0
    } else {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    };
    let cx = ax + t * vx;
    let cy = ay + t * vy;
    (px_n - cx) * (px_n - cx) + (py_n - cy) * (py_n - cy)
}

/// Grid-sample approximate mask coverage percentage (`0.0..=100.0`) accounting for erase strokes.
pub fn estimate_mask_coverage(strokes: &[MaskStroke], cols: usize, rows: usize) -> f32 {
    if strokes.is_empty() || cols == 0 || rows == 0 {
        return 0.0;
    }
    let mut covered = 0usize;
    let total = cols * rows;
    for r in 0..rows {
        let gy = (r as f32 + 0.5) / rows as f32;
        for c in 0..cols {
            let gx = (c as f32 + 0.5) / cols as f32;
            let mut active = false;
            for s in strokes {
                let rad_sq = s.radius_norm * s.radius_norm;
                let hit = if s.points_norm.len() == 1 {
                    let (ax, ay) = s.points_norm[0];
                    (gx - ax) * (gx - ax) + (gy - ay) * (gy - ay) <= rad_sq
                } else {
                    s.points_norm.windows(2).any(|w| {
                        dist_sq_to_segment(gx, gy, w[0].0, w[0].1, w[1].0, w[1].1) <= rad_sq
                    })
                };
                if hit {
                    active = !s.erase;
                }
            }
            if active {
                covered += 1;
            }
        }
    }
    ((covered as f32 / total as f32) * 100.0).clamp(0.0, 100.0)
}

pub(super) fn norm_from_bounds(pos: Point<Pixels>, bounds: Bounds<Pixels>) -> Option<(f32, f32)> {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 2.0 || h <= 2.0 {
        return None;
    }
    let nx = ((f32::from(pos.x) - f32::from(bounds.origin.x)) / w).clamp(0.0, 1.0);
    let ny = ((f32::from(pos.y) - f32::from(bounds.origin.y)) / h).clamp(0.0, 1.0);
    Some((nx, ny))
}
