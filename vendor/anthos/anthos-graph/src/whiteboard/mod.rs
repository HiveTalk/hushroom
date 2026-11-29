//! Excalidraw-grade whiteboard scene stored directly as block nodes on `#Whiteboard` pages.
//!
//! Because every canvas shape is a real [`Node`] on a page tagged [`builtin::CLASS_WHITEBOARD`]:
//! - `[[Page]]`, `#tag`, and `((block-uuid))` in shape labels or card embeds automatically populate
//!   `O(1)` reverse links (`referrers` and `backlinks`);
//! - `Graph::undo` and `Graph::redo` restore geometry, style, z-order, and links byte-for-byte;
//! - fractional-index `order` drives canvas z-ordering (`bring_to_front`, `send_to_back`);
//! - everything persists inside `brain.moxdb` with zero extra tables.

mod ops;

use crate::model::Eid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Diamond,
    StickyNote,
    Line,
    Arrow,
    FreeDraw,
    Text,
    PageCard,
    BlockCard,
}

impl ShapeKind {
    pub const ALL: [Self; 10] = [
        Self::Rect,
        Self::Ellipse,
        Self::Diamond,
        Self::StickyNote,
        Self::Line,
        Self::Arrow,
        Self::FreeDraw,
        Self::Text,
        Self::PageCard,
        Self::BlockCard,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Diamond => "diamond",
            Self::StickyNote => "sticky",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::FreeDraw => "freedraw",
            Self::Text => "text",
            Self::PageCard => "page",
            Self::BlockCard => "block",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "rect" => Self::Rect,
            "ellipse" => Self::Ellipse,
            "diamond" => Self::Diamond,
            "sticky" => Self::StickyNote,
            "line" => Self::Line,
            "arrow" => Self::Arrow,
            "freedraw" => Self::FreeDraw,
            "text" => Self::Text,
            "page" => Self::PageCard,
            "block" => Self::BlockCard,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillStyle {
    Transparent,
    Hachure,
    CrossHatch,
    Solid,
}

impl FillStyle {
    pub fn code(self) -> &'static str {
        match self {
            Self::Transparent => "none",
            Self::Hachure => "hachure",
            Self::CrossHatch => "cross",
            Self::Solid => "solid",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s {
            "hachure" => Self::Hachure,
            "cross" => Self::CrossHatch,
            "solid" => Self::Solid,
            _ => Self::Transparent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeStyle {
    /// Theme-aware palette slot (`0..=7`: Slate, Indigo, Emerald, Amber, Rose, Violet, Cyan, Zinc).
    pub stroke_color: u8,
    pub fill_color: u8,
    pub fill_style: FillStyle,
    /// Stroke width in logical pixels (`1..=8`).
    pub stroke_width: u8,
    /// Sloppiness / roughness (`0` = architect smooth, `1` = artist hachure, `2` = cartoonist).
    pub roughness: u8,
    /// Deterministic seed for hand-drawn jitter.
    pub seed: u32,
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self {
            stroke_color: 0,
            fill_color: 0,
            fill_style: FillStyle::Hachure,
            stroke_width: 2,
            roughness: 1,
            seed: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self { pan_x: 0.0, pan_y: 0.0, zoom: 1.0 }
    }
}

impl Viewport {
    pub fn screen_to_world(self, sx: f32, sy: f32) -> (f32, f32) {
        let z = self.zoom.max(0.05);
        ((sx - self.pan_x) / z, (sy - self.pan_y) / z)
    }

    pub fn world_to_screen(self, wx: f32, wy: f32) -> (f32, f32) {
        (wx * self.zoom + self.pan_x, wy * self.zoom + self.pan_y)
    }

    pub(super) fn encode(self) -> String {
        format!("{:.2},{:.2},{:.4}", self.pan_x, self.pan_y, self.zoom)
    }

    pub(super) fn decode(s: &str) -> Option<Self> {
        let mut it = s.split(',');
        let pan_x = it.next()?.parse().ok()?;
        let pan_y = it.next()?.parse().ok()?;
        let zoom = it.next()?.parse::<f32>().ok()?.clamp(0.05, 20.0);
        Some(Self { pan_x, pan_y, zoom })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ShapeRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn resized_by(self, handle: ResizeHandle, dx: f32, dy: f32) -> Self {
        let Self { mut x, mut y, mut w, mut h } = self;
        match handle {
            ResizeHandle::NorthWest => {
                x += dx;
                w -= dx;
                y += dy;
                h -= dy;
            }
            ResizeHandle::NorthEast => {
                w += dx;
                y += dy;
                h -= dy;
            }
            ResizeHandle::SouthWest => {
                x += dx;
                w -= dx;
                h += dy;
            }
            ResizeHandle::SouthEast => {
                w += dx;
                h += dy;
            }
        }
        Self { x, y, w, h }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WhiteboardElement {
    pub eid: Eid,
    pub kind: ShapeKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Relative polyline points `(dx, dy)` from `(x, y)` for `Line`, `Arrow`, and `FreeDraw`.
    pub points: Vec<(f32, f32)>,
    pub style: ShapeStyle,
    /// Block title: text label, sticky note body, or `[[Page]]` / `((block))` embed reference.
    pub label: String,
    /// First resolved target entity when `kind` is `PageCard` or `BlockCard` (or linked in label).
    pub linked: Option<Eid>,
}

impl WhiteboardElement {
    /// Normalized `(min_x, min_y, max_x, max_y)` bounding box in world coordinates.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        if matches!(self.kind, ShapeKind::Line | ShapeKind::Arrow | ShapeKind::FreeDraw)
            && !self.points.is_empty()
        {
            let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
            let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
            for &(dx, dy) in &self.points {
                let (px, py) = (self.x + dx, self.y + dy);
                min_x = min_x.min(px);
                min_y = min_y.min(py);
                max_x = max_x.max(px);
                max_y = max_y.max(py);
            }
            return (min_x, min_y, max_x, max_y);
        }
        let min_x = self.x.min(self.x + self.w);
        let max_x = self.x.max(self.x + self.w);
        let min_y = self.y.min(self.y + self.h);
        let max_y = self.y.max(self.y + self.h);
        (min_x, min_y, max_x, max_y)
    }

    pub fn hit_test_handle(&self, wx: f32, wy: f32, pad: f32) -> Option<ResizeHandle> {
        let (min_x, min_y, max_x, max_y) = self.bounds();
        for (h, hx, hy) in [
            (ResizeHandle::NorthWest, min_x, min_y),
            (ResizeHandle::NorthEast, max_x, min_y),
            (ResizeHandle::SouthWest, min_x, max_y),
            (ResizeHandle::SouthEast, max_x, max_y),
        ] {
            if (wx - hx).abs() <= pad && (wy - hy).abs() <= pad {
                return Some(h);
            }
        }
        None
    }

    pub fn hit_test(&self, wx: f32, wy: f32, pad: f32) -> bool {
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow | ShapeKind::FreeDraw if self.points.len() >= 2 => {
                self.points.windows(2).any(| seg | {
                    let (x1, y1) = (self.x + seg[0].0, self.y + seg[0].1);
                    let (x2, y2) = (self.x + seg[1].0, self.y + seg[1].1);
                    dist_to_segment(wx, wy, x1, y1, x2, y2) <= pad
                })
            }
            ShapeKind::Ellipse => {
                let (cx, cy) = (self.x + self.w * 0.5, self.y + self.h * 0.5);
                let (rx, ry) = ((self.w * 0.5).abs() + pad, (self.h * 0.5).abs() + pad);
                rx > 0.0 && ry > 0.0 && ((wx - cx) / rx).powi(2) + ((wy - cy) / ry).powi(2) <= 1.0
            }
            _ => {
                let (min_x, min_y, max_x, max_y) = self.bounds();
                wx >= min_x - pad && wx <= max_x + pad && wy >= min_y - pad && wy <= max_y + pad
            }
        }
    }
}

fn dist_to_segment(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let len_sq = dx * dx + dy * dy;
    if len_sq <= f32::EPSILON {
        return (px - x1).hypot(py - y1);
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0);
    (px - (x1 + t * dx)).hypot(py - (y1 + t * dy))
}
