use crate::graph::Graph;
use crate::model::{builtin, Eid, Node, Value};
use crate::outliner::{add_unique, set_prop};

use super::{
    FillStyle, ResizeHandle, ShapeKind, ShapeRect, ShapeStyle, Viewport, WhiteboardElement,
};

#[derive(Clone, Debug)]
struct ShapeSpec {
    kind: ShapeKind,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    style: ShapeStyle,
    points: Vec<(f32, f32)>,
}

impl ShapeSpec {
    fn encode(&self) -> String {
        let pts: Vec<String> = self.points.iter().map(|(x, y)| format!("{x:.2}:{y:.2}")).collect();
        format!(
            "{}|{:.2},{:.2},{:.2},{:.2}|{},{},{},{},{},{}|{}",
            self.kind.code(),
            self.x,
            self.y,
            self.w,
            self.h,
            self.style.stroke_color,
            self.style.fill_color,
            self.style.fill_style.code(),
            self.style.stroke_width,
            self.style.roughness,
            self.style.seed,
            pts.join(";")
        )
    }

    fn decode(s: &str) -> Option<Self> {
        let mut parts = s.split('|');
        let kind = ShapeKind::from_code(parts.next()?)?;
        let mut geom = parts.next()?.split(',');
        let x = geom.next()?.parse().ok()?;
        let y = geom.next()?.parse().ok()?;
        let w = geom.next()?.parse().ok()?;
        let h = geom.next()?.parse().ok()?;
        let mut st = parts.next()?.split(',');
        let style = ShapeStyle {
            stroke_color: st.next()?.parse().ok()?,
            fill_color: st.next()?.parse().ok()?,
            fill_style: FillStyle::from_code(st.next()?),
            stroke_width: st.next()?.parse().ok()?,
            roughness: st.next()?.parse().ok()?,
            seed: st.next().and_then(|v| v.parse().ok()).unwrap_or(1),
        };
        let mut points = Vec::new();
        if let Some(pts_str) = parts.next()
            && !pts_str.is_empty()
        {
            for pair in pts_str.split(';') {
                if let Some((px, py)) = pair.split_once(':')
                    && let (Ok(px), Ok(py)) = (px.parse(), py.parse())
                {
                    points.push((px, py));
                }
            }
        }
        Some(Self { kind, x, y, w, h, style, points })
    }
}

impl Graph {
    /// Gets or creates a `#Whiteboard` page titled `title`.
    pub fn whiteboard(&mut self, title: &str) -> Option<Eid> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        if let Some(e) = self.page_by_name(title) {
            if !self.is_whiteboard(e) {
                self.transact(|g| {
                    g.edit(e, |n| {
                        n.tags.retain(|&t| t != builtin::CLASS_PAGE);
                        add_unique(&mut n.tags, builtin::CLASS_WHITEBOARD);
                    });
                });
            }
            return Some(e);
        }
        Some(self.transact(|g| {
            let eid = g.alloc();
            let mut n = g.blank(title, Some(title.to_lowercase()), None, None, String::new());
            n.tags = vec![builtin::CLASS_WHITEBOARD];
            g.put(eid, Some(n));
            eid
        }))
    }

    pub fn is_whiteboard(&self, eid: Eid) -> bool {
        self.node(eid).is_some_and(|n| n.is_page() && n.tags.contains(&builtin::CLASS_WHITEBOARD))
    }

    /// All `#Whiteboard` pages in the graph.
    pub fn whiteboards(&self) -> Vec<Eid> {
        self.referrers(builtin::CLASS_WHITEBOARD)
            .iter()
            .copied()
            .filter(|&e| !self.is_recycled(e) && self.node(e).is_some_and(Node::is_page))
            .collect()
    }

    pub fn whiteboard_viewport(&self, wb_page: Eid) -> Viewport {
        match self.node(wb_page).and_then(|n| n.prop(builtin::PROP_WB_VIEWPORT)) {
            Some(Value::Text(s)) => Viewport::decode(s).unwrap_or_default(),
            _ => Viewport::default(),
        }
    }

    pub fn set_whiteboard_viewport(&mut self, wb_page: Eid, vp: Viewport) -> bool {
        if !self.is_whiteboard(wb_page) {
            return false;
        }
        self.transact(|g| {
            g.edit(wb_page, |n| {
                set_prop(&mut n.props, builtin::PROP_WB_VIEWPORT, Some(Value::Text(vp.encode())));
            })
        })
    }

    /// Updates the camera viewport prop without recording an undo/redo step.
    pub fn set_whiteboard_viewport_silent(&mut self, wb_page: Eid, vp: Viewport) -> bool {
        if !self.is_whiteboard(wb_page) {
            return false;
        }
        if let Some(Some(n)) = self.nodes.get_mut(wb_page as usize) {
            set_prop(&mut n.props, builtin::PROP_WB_VIEWPORT, Some(Value::Text(vp.encode())));
            return true;
        }
        false
    }

    /// Appends a new shape onto `wb_page` (at the top of the z-order).
    /// `label` is parsed through the standard outliner parser so `[[Page]]`, `#tag`, and `((uuid))`
    /// references automatically register in the graph's `O(1)` backlink index.
    pub fn add_shape(&mut self, wb_page: Eid, kind: ShapeKind, rect: ShapeRect, label: &str) -> Option<Eid> {
        if !self.is_whiteboard(wb_page) {
            return None;
        }
        let ShapeRect { x, y, w, h } = rect;
        let points = match kind {
            ShapeKind::Line | ShapeKind::Arrow => vec![(0.0, 0.0), (w, h)],
            ShapeKind::FreeDraw => vec![(0.0, 0.0)],
            _ => Vec::new(),
        };
        Some(self.transact(|g| {
            let prev = g.children(wb_page).last().copied();
            let eid = g.create_block(wb_page, prev, label).expect("wb_page is a valid page");
            let spec = ShapeSpec {
                kind,
                x,
                y,
                w,
                h,
                style: ShapeStyle { seed: eid.wrapping_mul(2_654_435_761), ..ShapeStyle::default() },
                points,
            };
            g.edit(eid, |n| {
                set_prop(&mut n.props, builtin::PROP_WB_SHAPE, Some(Value::Text(spec.encode())));
            });
            eid
        }))
    }

    /// Embeds a live `[[Page]]` or `((block-uuid))` card on `wb_page`.
    pub fn add_embed_card(&mut self, wb_page: Eid, target: Eid, x: f32, y: f32) -> Option<Eid> {
        let node = self.node(target)?;
        let (kind, w, h, label) = if node.is_page() {
            (ShapeKind::PageCard, 260.0, 160.0, format!("[[{}]]", node.title))
        } else {
            (ShapeKind::BlockCard, 260.0, 110.0, format!("(({}))", crate::parse::format_uuid(node.uuid)))
        };
        self.add_shape(wb_page, kind, ShapeRect::new(x, y, w, h), &label)
    }

    pub fn move_resize_shape(&mut self, shape_eid: Eid, rect: ShapeRect) -> bool {
        let ShapeRect { x, y, w, h } = rect;
        self.edit_shape_spec(shape_eid, |spec| {
            spec.x = x;
            spec.y = y;
            spec.w = w;
            spec.h = h;
            if matches!(spec.kind, ShapeKind::Line | ShapeKind::Arrow) && spec.points.len() == 2 {
                spec.points[1] = (w, h);
            }
        })
    }

    /// Applies a resize handle drag `(dx, dy)` in world coordinates from an `orig` bounding box.
    pub fn resize_shape_from_handle(
        &mut self,
        shape_eid: Eid,
        handle: ResizeHandle,
        orig: ShapeRect,
        dx: f32,
        dy: f32,
    ) -> bool {
        let ShapeRect { mut x, mut y, mut w, mut h } = orig;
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
        self.move_resize_shape(shape_eid, ShapeRect::new(x, y, w, h))
    }

    pub fn set_shape_points(&mut self, shape_eid: Eid, points: Vec<(f32, f32)>) -> bool {
        self.edit_shape_spec(shape_eid, |spec| spec.points = points)
    }

    pub fn style_shape(&mut self, shape_eid: Eid, style: ShapeStyle) -> bool {
        self.edit_shape_spec(shape_eid, |spec| spec.style = style)
    }

    fn edit_shape_spec(&mut self, shape_eid: Eid, f: impl FnOnce(&mut ShapeSpec)) -> bool {
        let Some(mut spec) = self
            .node(shape_eid)
            .and_then(|n| n.prop(builtin::PROP_WB_SHAPE))
            .and_then(|v| match v {
                Value::Text(s) => ShapeSpec::decode(s),
                _ => None,
            })
        else {
            return false;
        };
        f(&mut spec);
        let encoded = spec.encode();
        self.transact(|g| {
            g.edit(shape_eid, |n| {
                set_prop(&mut n.props, builtin::PROP_WB_SHAPE, Some(Value::Text(encoded)));
            })
        })
    }

    /// Moves `shape_eid` to the top of its whiteboard's z-order.
    pub fn bring_to_front(&mut self, shape_eid: Eid) -> bool {
        let Some(parent) = self.node(shape_eid).and_then(|n| n.parent) else { return false };
        let Some(&last) = self.children(parent).last() else { return false };
        if last == shape_eid {
            return false;
        }
        self.transact(|g| g.move_to(shape_eid, parent, Some(last)))
    }

    /// Moves `shape_eid` to the bottom of its whiteboard's z-order.
    pub fn send_to_back(&mut self, shape_eid: Eid) -> bool {
        let Some(parent) = self.node(shape_eid).and_then(|n| n.parent) else { return false };
        if self.children(parent).first() == Some(&shape_eid) {
            return false;
        }
        self.transact(|g| g.move_to(shape_eid, parent, None))
    }

    /// Decodes a single whiteboard shape node.
    pub fn shape(&self, shape_eid: Eid) -> Option<WhiteboardElement> {
        let n = self.node(shape_eid)?;
        let spec = match n.prop(builtin::PROP_WB_SHAPE)? {
            Value::Text(s) => ShapeSpec::decode(s)?,
            _ => return None,
        };
        Some(WhiteboardElement {
            eid: shape_eid,
            kind: spec.kind,
            x: spec.x,
            y: spec.y,
            w: spec.w,
            h: spec.h,
            points: spec.points,
            style: spec.style,
            label: self.display_title(shape_eid),
            linked: n.refs.first().copied(),
        })
    }

    /// All shapes on `wb_page` in back-to-front paint order.
    pub fn shapes(&self, wb_page: Eid) -> Vec<WhiteboardElement> {
        self.children(wb_page).iter().filter_map(|&e| self.shape(e)).collect()
    }

    /// Topmost shape at world coordinates `(wx, wy)` within `pad` logical pixels.
    pub fn hit_test_whiteboard(&self, wb_page: Eid, wx: f32, wy: f32, pad: f32) -> Option<Eid> {
        self.children(wb_page)
            .iter()
            .rev()
            .copied()
            .find(|&e| self.shape(e).is_some_and(|s| s.hit_test(wx, wy, pad)))
    }
}
