//! Tooltip matching `shadcn/ui` v4 (`registry/new-york-v4/ui/tooltip.tsx`).
//!
//! Upstream class spec:
//! `z-50 w-fit animate-in rounded-md bg-foreground px-3 py-1.5 text-xs text-background fade-in-0 zoom-in-95`
//!
//! Powered by [`anthos_primitives::HoverIntent`] and [`anthos_primitives::Popper`] so
//! trigger and tooltip dimensions are measured dynamically on every side (`Top`,
//! `Bottom`, `Left`, `Right`) with automatic collision flipping and clean hover exit.

use std::time::Duration;

use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
pub use anthos_primitives::Side;
use anthos_primitives::{slot_id, Align, HoverIntent, Popper};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Tooltip {
    id: ElementId,
    style: StyleRefinement,
    text: SharedString,
    side: Side,
    full_width: bool,
    trigger: Option<AnyElement>,
    open: Option<bool>,
}

impl Tooltip {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            text: text.into(),
            side: Side::Top,
            full_width: false,
            trigger: None,
            open: None,
        }
    }

    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }
}

impl Styled for Tooltip {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Tooltip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let text = self.text;
        let style = self.style;

        let make_bubble = {
            let style = style.clone();
            move || {
                refine_style(
                    div()
                        .flex()
                        .items_center()
                        .px_3()
                        .py_1p5()
                        .rounded(theme.radius_md())
                        .bg(theme.foreground)
                        .text_color(theme.background)
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .elevation_md(&theme)
                        .child(text),
                    &style,
                )
            }
        };

        let Some(trigger) = self.trigger else {
            return make_bubble().id(self.id).into_any_element();
        };

        let intent = HoverIntent::new(
            &self.id,
            self.open,
            Duration::from_millis(120),
            Duration::from_millis(60),
            None,
            window,
            cx,
        );
        let is_open = intent.is_open(cx);

        let trigger_el = if self.open.is_none() {
            intent
                .bind_trigger(
                    div()
                        .id(slot_id(&self.id, "trigger"))
                        .when(self.full_width, |d| d.w_full().min_w_0().flex().flex_col())
                        .when(!self.full_width, |d| d.flex().items_center())
                        .child(trigger),
                )
                .into_any_element()
        } else {
            trigger
        };

        Popper::new(self.id)
            .open(is_open)
            .full_width(self.full_width)
            .side(self.side)
            .align(Align::Center)
            .side_offset(px(6.0))
            .priority(80)
            .interactive(false)
            .trigger(trigger_el)
            .content(move |_win, _app| make_bubble())
            .into_any_element()
    }
}
