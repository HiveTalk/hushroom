//! Capture-phase axis-locked wheel routing (`ScrollableMask`) and rounded viewport
//! corner notch masking (`RoundedFrameCover`) adapted from `gpui-kit`.

use std::cell::RefCell;
use std::rc::Rc;

use anthos_core::ActiveTheme;
use gpui::{
    px, relative, App, Axis, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IsZero as _,
    LayoutId, OngoingScroll, Pixels, Point, Position, ScrollDelta, ScrollEvent, ScrollHandle,
    Style, Window,
};

/// Default element ID anchored to caller source location so sibling masks never share gesture locks.
#[inline]
#[track_caller]
fn caller_id() -> ElementId {
    ElementId::CodeLocation(*std::panic::Location::caller())
}

/// Paints background-colored corner notches over a rounded scroll viewport so scrolled children
/// cannot bleed square corners outside the parent border arc.
pub struct RoundedFrameCover {
    corner_radii: Corners<Pixels>,
    backdrop: Option<Hsla>,
    frame_border: Pixels,
}

impl RoundedFrameCover {
    pub fn uniform(radius: Pixels) -> Self {
        Self {
            corner_radii: Corners::all(radius),
            backdrop: None,
            frame_border: px(0.0),
        }
    }

    pub fn corners(corner_radii: Corners<Pixels>) -> Self {
        Self {
            corner_radii,
            backdrop: None,
            frame_border: px(0.0),
        }
    }

    pub fn frame_border(mut self, width: Pixels) -> Self {
        self.frame_border = width;
        self
    }

    pub fn backdrop(mut self, color: Hsla) -> Self {
        self.backdrop = Some(color);
        self
    }
}


impl Element for RoundedFrameCover {
    type RequestLayoutState = ();
    type PrepaintState = Bounds<Pixels>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.inset.top = px(0.0).into();
        style.inset.left = px(0.0).into();
        style.flex_grow = 1.0;
        style.flex_shrink = 1.0;
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        bounds
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        cover_bounds: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut bounds = *cover_bounds;
        if !self.frame_border.is_zero() {
            bounds.origin.x -= self.frame_border;
            bounds.origin.y -= self.frame_border;
            bounds.size.width += self.frame_border * 2.0;
            bounds.size.height += self.frame_border * 2.0;
        }
        let r = self.corner_radii;
        if r.top_left <= px(0.5)
            && r.top_right <= px(0.5)
            && r.bottom_left <= px(0.5)
            && r.bottom_right <= px(0.5)
        {
            return;
        }
        let backdrop = self.backdrop.unwrap_or_else(|| cx.theme().background);
        let corners = [
            (bounds.origin, 1.0_f32, 1.0_f32, r.top_left),
            (bounds.top_right(), -1.0, 1.0, r.top_right),
            (bounds.bottom_right(), -1.0, -1.0, r.bottom_right),
            (
                Point {
                    x: bounds.origin.x,
                    y: bounds.bottom_right().y,
                },
                1.0,
                -1.0,
                r.bottom_left,
            ),
        ];
        for (corner, x_dir, y_dir, radius) in corners {
            if radius <= px(0.5) {
                continue;
            }
            if let Some(path) = corner_notch_path(corner, x_dir, y_dir, radius) {
                let _ = window.paint_path(path, backdrop);
            }
        }
    }
}

fn corner_notch_path(
    corner: Point<Pixels>,
    x_dir: f32,
    y_dir: f32,
    radius: Pixels,
) -> Option<gpui::Path> {
    let mut builder = gpui::PathBuilder::fill();
    builder.move_to(corner);
    builder.line_to(Point {
        x: corner.x + radius * x_dir,
        y: corner.y,
    });
    builder.arc_to(
        Point {
            x: radius,
            y: radius,
        },
        px(0.0),
        false,
        x_dir * y_dir < 0.0,
        Point {
            x: corner.x,
            y: corner.y + radius * y_dir,
        },
    );
    builder.close();
    builder.build().ok()
}

/// Capture-phase wheel isolator preventing nested horizontal/vertical scrollers and
/// sidebars/menus from leaking scroll events into parent scroll containers until edge reach.
pub struct ScrollableMask {
    axis: Axis,
    id: ElementId,
    scroll_handle: ScrollHandle,
    vertical_wheel: bool,
}

impl ScrollableMask {
    #[track_caller]
    pub fn new(axis: Axis, scroll_handle: &ScrollHandle) -> Self {
        Self {
            axis,
            id: caller_id(),
            scroll_handle: scroll_handle.clone(),
            vertical_wheel: false,
        }
    }

    /// Maps plain mouse-wheel vertical line deltas onto horizontal scrolling for horizontal tab strips.
    #[track_caller]
    pub fn vertical_wheel(scroll_handle: &ScrollHandle) -> Self {
        Self {
            vertical_wheel: true,
            ..Self::new(Axis::Horizontal, scroll_handle)
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }
}


impl Element for ScrollableMask {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        let suffix = match self.axis {
            Axis::Horizontal => "h_scroll_mask",
            Axis::Vertical => "v_scroll_mask",
        };
        Some((self.id.clone(), suffix).into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.inset.top = px(0.0).into();
        style.inset.left = px(0.0).into();
        style.flex_grow = 1.0;
        style.flex_shrink = 1.0;
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        _: &mut App,
    ) {
        let is_horizontal = matches!(self.axis, Axis::Horizontal);
        let vertical_wheel = self.vertical_wheel;
        let line_height = window.line_height();
        let bounds = hitbox.bounds;
        let ongoing_scroll = global_id
            .map(|gid| {
                window.with_element_state::<Rc<RefCell<OngoingScroll>>, _>(gid, |state, _| {
                    let s = state.unwrap_or_default();
                    (s.clone(), s)
                })
            })
            .unwrap_or_default();

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let view_id = window.current_view();
            let scroll_handle = self.scroll_handle.clone();
            let hitbox_id = hitbox.id;
            let ongoing = ongoing_scroll.clone();

            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !hitbox_id.should_handle_scroll(window) {
                    return;
                }

                let mut offset = scroll_handle.offset();
                let mut delta = event.delta.pixel_delta(line_height);
                let max_offset = scroll_handle.max_offset();

                if vertical_wheel {
                    let ScrollDelta::Lines(lines) = event.delta else {
                        return;
                    };
                    if lines.x != 0.0 || lines.y == 0.0 || !lines.y.is_finite() {
                        return;
                    }
                    let axis_max = max_offset.x.max(px(0.0));
                    let current = offset.x.clamp(-axis_max, px(0.0));
                    let next = (current + delta.y).clamp(-axis_max, px(0.0));
                    if next == current {
                        return;
                    }
                    offset.x = next;
                    scroll_handle.set_offset(offset);
                    cx.notify(view_id);
                    cx.stop_propagation();
                    return;
                }

                if is_horizontal && !delta.y.is_zero() && max_offset.x <= px(0.5) {
                    return;
                }

                if event.delta.precise() {
                    ongoing.borrow_mut().filter(&mut delta, event.touch_phase);
                }

                if !delta.x.is_zero() && !delta.y.is_zero() {
                    if delta.x.abs() > delta.y.abs() {
                        delta.y = px(0.0);
                    } else {
                        delta.x = px(0.0);
                    }
                }

                if !is_horizontal {
                    let axis_max = max_offset.y.max(px(0.0));
                    let current = offset.y.clamp(-axis_max, px(0.0));
                    let next = (current + delta.y).clamp(-axis_max, px(0.0));
                    if next == current {
                        return;
                    }
                    offset.y = next;
                    scroll_handle.set_offset(offset);
                    cx.notify(view_id);
                    cx.stop_propagation();
                    return;
                }

                offset.x = (offset.x + delta.x).clamp(-max_offset.x.max(px(0.0)), px(0.0));
                if offset != scroll_handle.offset() {
                    scroll_handle.set_offset(offset);
                    cx.notify(view_id);
                    cx.stop_propagation();
                }
            });
        });
    }
}
