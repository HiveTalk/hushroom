//! ScrollArea component matching shadcn/ui.
//!
//! Augments native scroll functionality with custom styled overlay scrollbars.

use anthos_core::{refine_style, ActiveTheme};
use anthos_scroll::{SmoothScrollState, SmoothScrollViewport};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, IntoElement, ParentElement, Pixels, RenderOnce,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    style: StyleRefinement,
    height: Option<Pixels>,
    width: Option<Pixels>,
    children: Vec<AnyElement>,
}

impl ScrollArea {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            height: None,
            width: None,
            children: Vec::new(),
        }
    }

    pub fn h(mut self, h: Pixels) -> Self {
        self.height = Some(h);
        self
    }

    pub fn w(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
        self
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let scroll_state = window.use_keyed_state(
            (self.id.clone(), "scroll_area_state"),
            cx,
            |_, _| SmoothScrollState::new(),
        );

        let mut viewport = SmoothScrollViewport::new(
            (self.id.clone(), "viewport"),
            &scroll_state,
        );
        for child in self.children {
            viewport = viewport.child(child);
        }

        let root = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .rounded(theme.control_radius(theme.radius_md()))
            .border_1()
            .border_color(theme.effective_border())
            .when_some(self.height, |this, h| this.h(h))
            .when_some(self.width, |this, w| this.w(w))
            .child(viewport);

        refine_style(root, &self.style)
    }
}
