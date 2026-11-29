//! Displays content within a desired aspect ratio (`width / height`).

use anthos_core::refine_style;
use gpui::{
    div, prelude::*, px, relative, size, AnyElement, App, AvailableSpace, Bounds, Element,
    ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels,
    RenderOnce, Style, StyleRefinement, Styled, Window,
};

/// Zero-paint Taffy leaf element whose measured height equals `resolved_width / ratio`,
/// locking the parent container to the exact target aspect ratio regardless of child content.
struct AspectRatioStrut {
    ratio: f32,
}

impl Element for AspectRatioStrut {
    type RequestLayoutState = ();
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
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let ratio = if self.ratio.is_finite() && self.ratio > 0.0 {
            self.ratio
        } else {
            16.0 / 9.0
        };
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let layout_id =
            window.request_measured_layout(style, move |known, avail, _window, _cx| {
                let w = known
                    .width
                    .or(match avail.width {
                        AvailableSpace::Definite(px_w) => Some(px_w),
                        _ => None,
                    })
                    .unwrap_or(px(0.0));
                let h = px((f32::from(w) / ratio).max(0.0));
                size(w, h)
            });
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

#[derive(IntoElement)]
pub struct AspectRatio {
    style: StyleRefinement,
    id: Option<ElementId>,
    pub ratio: f32,
    children: Vec<AnyElement>,
}

impl AspectRatio {
    pub fn new(ratio: f32) -> Self {
        Self {
            style: StyleRefinement::default(),
            id: None,
            ratio: if !ratio.is_finite() || ratio <= 0.0 {
                16.0 / 9.0
            } else {
                ratio
            },
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for AspectRatio {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AspectRatio {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for AspectRatio {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let el = div()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(AspectRatioStrut { ratio: self.ratio })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .children(self.children),
            );

        if let Some(id) = self.id {
            refine_style(el.id(id), &self.style).into_any_element()
        } else {
            refine_style(el, &self.style).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_positive_or_nan_ratio_falls_back_to_16_by_9() {
        assert!((AspectRatio::new(0.0).ratio - 16.0 / 9.0).abs() < 1e-5);
        assert!((AspectRatio::new(-2.0).ratio - 16.0 / 9.0).abs() < 1e-5);
        assert!((AspectRatio::new(f32::NAN).ratio - 16.0 / 9.0).abs() < 1e-5);
        assert!((AspectRatio::new(4.0 / 3.0).ratio - 4.0 / 3.0).abs() < 1e-5);
    }
}
