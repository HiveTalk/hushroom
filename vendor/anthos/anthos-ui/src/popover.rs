//! Floating Popover matching `shadcn/ui` v4 (`registry/new-york-v4/ui/popover.tsx`).
//!
//! Upstream class spec:
//! `z-50 w-72 rounded-md border bg-popover p-4 text-popover-foreground shadow-md outline-hidden data-[state=open]:animate-in data-[state=closed]:animate-out`

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_primitives::{slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, MouseButton, Pixels, RenderOnce,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    style: StyleRefinement,
    full_width: bool,
    open: Option<bool>,
    default_open: bool,
    side: Side,
    align: Align,
    side_offset: Pixels,
    width: Pixels,
    trigger: Option<AnyElement>,
    content: Option<AnyElement>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            full_width: false,
            open: None,
            default_open: false,
            side: Side::Bottom,
            align: Align::Center,
            side_offset: px(4.0),
            width: px(288.0), // w-72
            trigger: None,
            content: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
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

    pub fn side_offset(mut self, offset: Pixels) -> Self {
        self.side_offset = offset;
        self
    }

    pub fn offset_y(mut self, offset_y: Pixels) -> Self {
        self.side_offset = offset_y;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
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

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            self.id.clone(),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let is_open = state.get();
        let emit = state.emitter(self.on_open_change);
        let next_open = !is_open;

        let emit_trigger = emit.clone();
        let trigger_wrap = div()
            .id(slot_id(&self.id, "trigger"))
            .when(self.full_width, |d| d.w_full().min_w_0().flex().flex_col())
            .on_mouse_down(MouseButton::Left, move |_ev, win, app| {
                app.stop_propagation();
                emit_trigger(next_open, win, app);
            })
            .children(self.trigger);

        let width = self.width;
        let body = self.content;
        let content_style = self.style;

        Popper::new(self.id)
            .open(is_open)
            .full_width(self.full_width)
            .side(self.side)
            .align(self.align)
            .side_offset(self.side_offset)
            .priority(60)
            .on_open_change_arc(Some(emit))
            .trigger(trigger_wrap)
            .content(move |win, _app| {
                let clamped_w = width.min((win.viewport_size().width - px(24.0)).max(px(180.0)));
                let surface = div()
                    .w(clamped_w)
                    .min_w_0()
                    .p_4()
                    .surface_popover(&theme)
                    .children(body);
                refine_style(surface, &content_style)
            })
    }
}

impl Styled for Popover {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
