use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    div, point, prelude::*, px, relative, AnyElement, App, Bounds, Display, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, JustifyContent, LayoutId, Length, Pixels,
    Point, Position, Size, Style, Window,
};

use crate::popper::Side;

use super::ModalLayout;

/// Internal element that translates a modal panel along its entrance/exit vector
/// using `window.with_element_offset` (zero Taffy relayout per frame).
pub(super) struct ModalSlideElement {
    pub(super) layout: ModalLayout,
    pub(super) progress: Rc<Cell<f32>>,
    pub(super) drag_offset: Point<Pixels>,
    pub(super) fade_content: bool,
    pub(super) child: Option<AnyElement>,
}

pub(super) struct ModalSlideLayoutState {
    child: AnyElement,
    child_layout_id: LayoutId,
}

impl Element for ModalSlideElement {
    type RequestLayoutState = ModalSlideLayoutState;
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
        let t = self.progress.get().clamp(0.0, 1.0);
        let raw_child = self.child.take().expect("ModalSlideElement child");
        let mut child = if self.fade_content && t < 0.999 {
            div().flex().max_w_full().opacity(t).child(raw_child).into_any_element()
        } else {
            raw_child
        };
        let child_layout_id = child.request_layout(window, cx);
        let style = match self.layout {
            ModalLayout::Centered => Style {
                display: Display::Flex,
                justify_content: Some(JustifyContent::Center),
                size: Size {
                    width: relative(1.0).into(),
                    height: Length::Auto,
                },
                ..Style::default()
            },
            ModalLayout::Edge(side) => {
                let mut s = Style {
                    position: Position::Absolute,
                    display: Display::Flex,
                    ..Style::default()
                };
                match side {
                    Side::Right => {
                        s.inset.top = px(0.0).into();
                        s.inset.right = px(0.0).into();
                        s.inset.bottom = px(0.0).into();
                    }
                    Side::Left => {
                        s.inset.top = px(0.0).into();
                        s.inset.left = px(0.0).into();
                        s.inset.bottom = px(0.0).into();
                    }
                    Side::Top => {
                        s.inset.top = px(0.0).into();
                        s.inset.left = px(0.0).into();
                        s.inset.right = px(0.0).into();
                    }
                    Side::Bottom => {
                        s.inset.bottom = px(0.0).into();
                        s.inset.left = px(0.0).into();
                        s.inset.right = px(0.0).into();
                    }
                }
                s
            }
        };
        let layout_id = window.request_layout(style, [child_layout_id], cx);
        (
            layout_id,
            ModalSlideLayoutState {
                child,
                child_layout_id,
            },
        )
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
        let panel_size = window.layout_bounds(request_layout.child_layout_id).size;
        let t = self.progress.get().clamp(0.0, 1.0);
        let inv = 1.0 - t;

        let offset = match self.layout {
            ModalLayout::Centered => point(px(0.0), px(inv * 6.0)),
            ModalLayout::Edge(Side::Right) => point(panel_size.width * inv, px(0.0)),
            ModalLayout::Edge(Side::Left) => point(-panel_size.width * inv, px(0.0)),
            ModalLayout::Edge(Side::Top) => point(px(0.0), -panel_size.height * inv),
            ModalLayout::Edge(Side::Bottom) => point(px(0.0), panel_size.height * inv),
        };
        let offset = point(offset.x + self.drag_offset.x, offset.y + self.drag_offset.y);

        window.with_element_offset(offset, |window| {
            request_layout.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        request_layout.child.paint(window, cx);
    }
}
