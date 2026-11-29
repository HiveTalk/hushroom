//! HoverCard matching `shadcn/ui` v4 (`registry/new-york-v4/ui/hover-card.tsx`).
//!
//! Upstream class spec:
//! `z-50 w-64 rounded-md border bg-popover p-4 text-popover-foreground shadow-md outline-hidden data-[state=open]:animate-in data-[state=closed]:animate-out`
//!
//! Uses [`anthos_primitives::HoverIntent`] with a pointer grace bridge across both
//! trigger and card surface so moving onto interactive content inside the card keeps
//! it open, and moving away reliably closes it.

use std::sync::Arc;
use std::time::Duration;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_primitives::{slot_id, Align, HoverIntent, Popper, Side};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, Pixels, RenderOnce,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct HoverCard {
    id: ElementId,
    style: StyleRefinement,
    open: Option<bool>,
    side: Side,
    align: Align,
    width: Pixels,
    trigger: Option<AnyElement>,
    content: Option<AnyElement>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl HoverCard {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            open: None,
            side: Side::Bottom,
            align: Align::Center,
            width: px(288.0),
            trigger: None,
            content: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for HoverCard {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for HoverCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let intent = HoverIntent::new(
            &self.id,
            self.open,
            Duration::from_millis(160),
            Duration::from_millis(150),
            self.on_open_change.clone(),
            window,
            cx,
        );
        let is_open = intent.is_open(cx);

        let trigger_wrap = intent.bind_trigger(
            div()
                .id(slot_id(&self.id, "trigger"))
                .children(self.trigger),
        );

        let card_id = self.id.clone();
        let width = self.width;
        let body = self.content;
        let style = self.style;
        let surface_intent = intent;

        Popper::new(self.id)
            .open(is_open)
            .side(self.side)
            .align(self.align)
            .side_offset(px(4.0))
            .priority(65)
            .interactive(false)
            .on_open_change_arc(self.on_open_change)
            .trigger(trigger_wrap)
            .content(move |_win, _app| {
                surface_intent.bind_surface(refine_style(
                    div()
                        .id(slot_id(&card_id, "card_body"))
                        .occlude()
                        .w(width)
                        .p_4()
                        .surface_popover(&theme)
                        .children(body),
                    &style,
                ))
            })
    }
}
