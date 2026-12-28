//! Touch long-press wrapper (`LongPress`).
//!
//! GPUI's touch recognizer emits [`LongPressEvent`] when a touch holds
//! still past its long-press duration. This element forwards that to
//! `on_long_press` while the press began inside the child's bounds,
//! claims the gesture with `prevent_default` so the release does not
//! also tap the child, and stops propagation so an outer handler does
//! not fire. Mouse right-clicks are untouched: they keep their own
//! path, and this element only ever sees touch gestures.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, LongPressEvent, Pixels, Point, TouchPhase, Window,
};

/// Headless long-press wrapper around any visual child element.
pub struct LongPress {
    id: ElementId,
    child: AnyElement,
    on_long_press: Option<Arc<dyn Fn(Point<Pixels>, &mut Window, &mut App) + 'static>>,
}

impl LongPress {
    pub fn new(id: impl Into<ElementId>, child: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            child: child.into_any_element(),
            on_long_press: None,
        }
    }

    /// Called with the position where the touch began when the press is
    /// recognized as a long press.
    pub fn on_long_press(
        mut self,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_long_press = Some(Arc::new(handler));
        self
    }
}

impl Element for LongPress {
    type RequestLayoutState = ();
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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);

        let on_long_press = self.on_long_press.clone();
        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
            if !phase.bubble()
                || event.phase != TouchPhase::Started
                || window.default_prevented()
                || !bounds.contains(&event.start_position)
            {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if let Some(cb) = on_long_press.as_ref() {
                cb(event.start_position, window, cx);
            }
        });
    }
}
