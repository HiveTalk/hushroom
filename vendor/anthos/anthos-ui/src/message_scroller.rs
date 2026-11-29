//! Sticky auto-scrolling chat viewport & jump-to-bottom pill matching `shadcn/ui` v4 (`registry/new-york-v4/ui/message-scroller.tsx`).
//!
//! Upstream class spec:
//! - Root: `group/message-scroller relative flex-1 overflow-hidden`
//! - Button: `absolute bottom-3 left-1/2 -translate-x-1/2 z-10 rounded-full border border-border bg-background/95 shadow-md`
//!
//! Wraps [`SmoothScrollViewport`] with sticky auto-follow (`set_stick_to_bottom(true)`):
//! - Appending messages or streaming live AI tokens automatically glides to the bottom.
//! - Scrolling upward immediately pauses auto-follow so the user can inspect history undisturbed,
//!   surfacing the floating `↓` (`MessageScrollerButton`) pill to jump back down.

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_scroll::{SmoothScrollState, SmoothScrollViewport};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, FontWeight, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct MessageScroller {
    id: ElementId,
    state: Entity<SmoothScrollState>,
    auto_scroll: bool,
    jump_label: Option<SharedString>,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl MessageScroller {
    pub fn new(id: impl Into<ElementId>, state: &Entity<SmoothScrollState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            auto_scroll: true,
            jump_label: None,
            children: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    /// Automatically stay pinned to the bottom as content grows unless the user scrolls upward.
    pub fn auto_scroll(mut self, enabled: bool) -> Self {
        self.auto_scroll = enabled;
        self
    }

    /// Optional badge text beside the downward arrow (e.g. `"New messages"` or `"3 unread"`).
    pub fn jump_label(mut self, label: impl Into<SharedString>) -> Self {
        self.jump_label = Some(label.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        for c in children {
            self.children.push(c.into_any_element());
        }
        self
    }
}

impl ParentElement for MessageScroller {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for MessageScroller {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MessageScroller {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let auto = self.auto_scroll;
        self.state.update(cx, |s, _| s.set_stick_to_bottom(auto));

        let show_jump = !self.state.read(cx).is_near_bottom(28.0);
        let vp_id = slot_id(&self.id, "vp");
        let jump_id = slot_id(&self.id, "jump_btn");
        let jump_state = self.state.clone();

        let mut vp = SmoothScrollViewport::new(vp_id, &self.state);
        for child in self.children {
            vp = vp.child(child);
        }

        let jump_overlay = show_jump.then(|| {
            let pill = div()
                .id(jump_id)
                .px_3()
                .py_1p5()
                .rounded(theme.radius_full())
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover.opacity(0.96))
                .elevation_md(&theme)
                .hover(|s| s.bg(theme.accent))
                .on_click(move |_, window, app| {
                    jump_state.update(app, |s, cx| s.scroll_to_bottom(window, cx));
                })
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(Icon::new(Lucide::ArrowDown).size(px(13.0)))
                .children(self.jump_label);

            // Zero-reflow absolute bottom-centered dock
            div()
                .absolute()
                .bottom_3()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill)
        });

        let root = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(vp)
            .children(jump_overlay);

        refine_style(root, &self.style)
    }
}
