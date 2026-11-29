use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    point, px, AnyElement, App, Bounds, Display, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Position, Size, Style, Window,
};

use super::{place, Align, Side};

/// Internal deferred surface element that resolves exact `place(...)` coordinates
/// during the deferred prepaint pass on the same frame the trigger was measured.
pub(crate) struct PopperSurfaceElement {
    pub(crate) anchor_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) progress: Rc<Cell<f32>>,
    pub(crate) side: Side,
    pub(crate) align: Align,
    pub(crate) side_offset: Pixels,
    pub(crate) margin: Pixels,
    pub(crate) child: AnyElement,
}

pub(crate) struct PopperSurfaceLayoutState {
    child_layout_id: LayoutId,
}

impl Element for PopperSurfaceElement {
    type RequestLayoutState = PopperSurfaceLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let viewport = window.viewport_size();
        let max_w = (viewport.width - self.margin * 2.0).max(px(120.0));
        let max_h = (viewport.height - self.margin * 2.0).max(px(80.0));
        let child_layout_id = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            max_size: Size {
                width: max_w.into(),
                height: max_h.into(),
            },
            ..Style::default()
        };
        let layout_id = window.request_layout(style, [child_layout_id], cx);
        (layout_id, PopperSurfaceLayoutState { child_layout_id })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let child_bounds = window.layout_bounds(request_layout.child_layout_id);
        let anchor = self.anchor_bounds.get();
        let viewport = window.viewport_size();

        let (mut desired_origin, resolved_side) = place(
            anchor,
            child_bounds.size,
            viewport,
            self.side,
            self.align,
            self.side_offset,
            self.margin,
        );

        // Directional `slide-in-from-<side>-2` (4px) without triggering Taffy relayout.
        let t = self.progress.get().clamp(0.0, 1.0);
        let slide = px((1.0 - t) * 4.0);
        match resolved_side {
            Side::Bottom => desired_origin.y -= slide,
            Side::Top => desired_origin.y += slide,
            Side::Right => desired_origin.x -= slide,
            Side::Left => desired_origin.x += slide,
        }

        let offset = desired_origin - bounds.origin;
        let offset = point(offset.x.round(), offset.y.round());

        window.with_element_offset(offset, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Root element that measures `trigger` layout bounds in `prepaint` before
/// scheduling `deferred` floating content on the same frame.
pub(super) struct PopperRootElement {
    pub(super) id: ElementId,
    pub(super) full_width: bool,
    pub(super) anchor_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) trigger: AnyElement,
    pub(super) deferred_surface: AnyElement,
}

pub(super) struct PopperRootLayoutState {
    trigger_layout_id: LayoutId,
}

impl Element for PopperRootElement {
    type RequestLayoutState = PopperRootLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let trigger_layout_id = self.trigger.request_layout(window, cx);
        let surface_layout_id = self.deferred_surface.request_layout(window, cx);
        let mut style = Style {
            display: Display::Flex,
            ..Style::default()
        };
        style.min_size.width = px(0.0).into();
        style.max_size.width = gpui::relative(1.0).into();
        if self.full_width {
            style.size.width = gpui::relative(1.0).into();
        }
        let layout_id = window.request_layout(style, [trigger_layout_id, surface_layout_id], cx);
        (layout_id, PopperRootLayoutState { trigger_layout_id })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let measured = window.layout_bounds(request_layout.trigger_layout_id);
        self.anchor_bounds.set(measured);
        self.trigger.prepaint(window, cx);
        self.deferred_surface.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.trigger.paint(window, cx);
        self.deferred_surface.paint(window, cx);
    }
}
