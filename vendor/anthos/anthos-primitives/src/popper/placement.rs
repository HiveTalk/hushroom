use gpui::{point, px, Bounds, Pixels, Point, Size};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Side {
    Top,
    Right,
    #[default]
    Bottom,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

impl Side {
    pub fn opposite(self) -> Side {
        match self {
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

/// Default window-edge margin used by Anthos floating overlays.
pub const WINDOW_MARGIN: Pixels = px(8.0);

/// Compute the top-left origin for content of `size` anchored to `anchor`
/// inside a window of `viewport` size. Flips to the opposite side when the
/// preferred side overflows and the opposite side fits better, then shifts the
/// result to stay `margin` away from the window edges.
pub fn place(
    anchor: Bounds<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
    side: Side,
    align: Align,
    side_offset: Pixels,
    margin: Pixels,
) -> (Point<Pixels>, Side) {
    let fits = |s: Side| -> bool {
        match s {
            Side::Bottom => anchor.bottom() + side_offset + size.height <= viewport.height - margin,
            Side::Top => anchor.top() - side_offset - size.height >= margin,
            Side::Right => anchor.right() + side_offset + size.width <= viewport.width - margin,
            Side::Left => anchor.left() - side_offset - size.width >= margin,
        }
    };
    let side = if !fits(side) && fits(side.opposite()) {
        side.opposite()
    } else {
        side
    };

    let cross_x = match align {
        Align::Start => anchor.left(),
        Align::Center => anchor.left() + (anchor.size.width - size.width) / 2.0,
        Align::End => anchor.right() - size.width,
    };
    let cross_y = match align {
        Align::Start => anchor.top(),
        Align::Center => anchor.top() + (anchor.size.height - size.height) / 2.0,
        Align::End => anchor.bottom() - size.height,
    };
    let mut origin = match side {
        Side::Bottom => point(cross_x, anchor.bottom() + side_offset),
        Side::Top => point(cross_x, anchor.top() - side_offset - size.height),
        Side::Right => point(anchor.right() + side_offset, cross_y),
        Side::Left => point(anchor.left() - side_offset - size.width, cross_y),
    };
    let max_x = (viewport.width - margin - size.width).max(margin);
    let max_y = (viewport.height - margin - size.height).max(margin);
    origin.x = origin.x.clamp(margin, max_x);
    origin.y = origin.y.clamp(margin, max_y);
    (origin, side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn places_bottom_center_without_collision() {
        let anchor = Bounds::new(point(px(200.0), px(100.0)), size(px(80.0), px(36.0)));
        let content = size(px(160.0), px(120.0));
        let viewport = size(px(800.0), px(600.0));

        let (origin, resolved) = place(
            anchor,
            content,
            viewport,
            Side::Bottom,
            Align::Center,
            px(4.0),
            px(8.0),
        );

        assert_eq!(resolved, Side::Bottom);
        assert_eq!(origin.x, px(160.0)); // 200 + (80 - 160) / 2
        assert_eq!(origin.y, px(140.0)); // 100 + 36 + 4
    }

    #[test]
    fn flips_bottom_to_top_when_overflowing_viewport_bottom() {
        let anchor = Bounds::new(point(px(200.0), px(520.0)), size(px(100.0), px(36.0)));
        let content = size(px(180.0), px(140.0));
        let viewport = size(px(800.0), px(600.0));

        let (origin, resolved) = place(
            anchor,
            content,
            viewport,
            Side::Bottom,
            Align::Start,
            px(4.0),
            px(8.0),
        );

        assert_eq!(resolved, Side::Top);
        assert_eq!(origin.x, px(200.0));
        assert_eq!(origin.y, px(376.0)); // 520 - 4 - 140
    }

    #[test]
    fn clamps_horizontal_overflow_to_window_margin() {
        let anchor = Bounds::new(point(px(740.0), px(100.0)), size(px(50.0), px(32.0)));
        let content = size(px(220.0), px(80.0));
        let viewport = size(px(800.0), px(600.0));

        let (origin, _) = place(
            anchor,
            content,
            viewport,
            Side::Bottom,
            Align::Start,
            px(4.0),
            px(8.0),
        );

        assert_eq!(origin.x, px(572.0)); // 800 - 8 - 220
    }
}
