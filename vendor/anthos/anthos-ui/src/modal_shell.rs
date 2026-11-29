//! Composable modal container (`ModalShell`) powered by [`ModalPortal`], bounded
//! [`ScrollArea`] body, [`SurfaceScope`] card-nesting flattening, and focusable close control.

use std::sync::Arc;

use anthos_core::{modal_shadow, refine_style, ActiveTheme, Space};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, ModalLayout, ModalPortal};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, ParentElement, Pixels,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

use crate::layout::{SurfaceParentCtx, SurfaceScope};
use crate::pressable::Pressable;
use crate::scroll_area::ScrollArea;
use crate::typography::Text;

/// Reusable accessible modal frame used by [`Dialog`](crate::Dialog),
/// [`AlertDialog`](crate::AlertDialog), and custom modal workflows.
#[derive(IntoElement)]
pub struct ModalShell {
    id: ElementId,
    style: StyleRefinement,
    open: bool,
    layout: ModalLayout,
    priority: usize,
    width: Pixels,
    max_body_height: Option<Pixels>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    show_close_button: bool,
    dismiss_on_backdrop: bool,
    dismiss_on_escape: bool,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl ModalShell {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            open: false,
            layout: ModalLayout::Centered,
            priority: 90,
            width: px(480.0),
            max_body_height: None,
            title: None,
            description: None,
            show_close_button: true,
            dismiss_on_backdrop: true,
            dismiss_on_escape: true,
            children: Vec::new(),
            footer: None,
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn layout(mut self, layout: ModalLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn max_body_height(mut self, height: Pixels) -> Self {
        self.max_body_height = Some(height);
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }

    pub fn dismiss_on_backdrop(mut self, dismiss: bool) -> Self {
        self.dismiss_on_backdrop = dismiss;
        self
    }

    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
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

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }

    pub fn on_open_change_arc(
        mut self,
        handler: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    ) -> Self {
        self.on_open_change = handler;
        self
    }
}

impl Styled for ModalShell {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ModalShell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ModalShell {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shell_id = self.id.clone();
        let style = self.style;
        let width = self.width;
        let max_body_height = self.max_body_height;
        let title = self.title;
        let description = self.description;
        let show_close = self.show_close_button;
        let body_children = self.children;
        let footer = self.footer;
        let on_open_change = self.on_open_change;
        let close_handler = on_open_change.clone();

        ModalPortal::new(self.id)
            .open(self.open)
            .layout(self.layout)
            .priority(self.priority)
            .dismiss_on_backdrop(self.dismiss_on_backdrop)
            .dismiss_on_escape(self.dismiss_on_escape)
            .on_open_change_arc(on_open_change)
            .content(move |win, _app| {
                let radius = theme.control_radius(theme.radius_lg());
                let pad = theme.space(Space::Xl);
                let gap = theme.space(Space::Lg);
                let body_max_h = max_body_height
                    .unwrap_or_else(|| (win.viewport_size().height - px(240.0)).max(px(160.0)));
                let has_body = !body_children.is_empty();
                let has_header = title.is_some() || description.is_some();

                let mut panel = div()
                    .id(slot_id(&shell_id, "shell"))
                    .role(Role::Dialog)
                    .when_some(title.clone(), |d, t| d.aria_label(t))
                    .relative()
                    .flex()
                    .flex_col()
                    .w(width)
                    .max_w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p(pad)
                    .gap(gap)
                    .rounded(radius)
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .border_1()
                    .border_color(theme.effective_border())
                    .shadow(modal_shadow(theme.profile.shadow_strength()));

                if show_close {
                    let close_cb = close_handler.clone();
                    panel = panel.child(
                        Pressable::new(slot_id(&shell_id, "close_x"))
                            .role(Role::Button)
                            .aria_label("Close")
                            .on_click(move |_ev, w, app| {
                                if let Some(ref cb) = close_cb {
                                    cb(false, w, app);
                                }
                            })
                            .absolute()
                            .top(theme.space(Space::Lg))
                            .right(theme.space(Space::Lg))
                            .p_1()
                            .rounded(theme.control_radius(theme.radius_xs()))
                            .opacity(0.75)
                            .child(
                                Icon::new(Lucide::X)
                                    .size(px(16.0))
                                    .color(theme.muted_foreground),
                            ),
                    );
                }

                if has_header {
                    panel = panel.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(Space::Sm))
                            .when(show_close, |d| d.pr(theme.space(Space::Xl)))
                            .when_some(title, |d, t| d.child(Text::title(t).w_full().min_w_0()))
                            .when_some(description, |d, desc| {
                                d.child(Text::body_sm(desc).muted().w_full().min_w_0())
                            }),
                    );
                }

                if has_body {
                    let scoped_body = SurfaceScope::new(
                        SurfaceParentCtx {
                            outer_radius: radius,
                            outer_pad: pad,
                            inside_card: true,
                        },
                        ScrollArea::new(slot_id(&shell_id, "body_scroll"))
                            .border_0()
                            .rounded(px(0.0))
                            .w_full()
                            .min_w_0()
                            .max_h(body_max_h)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(theme.space(Space::Md))
                                    .children(body_children),
                            ),
                    );
                    panel = panel.child(scoped_body);
                }

                if let Some(foot) = footer {
                    panel = panel.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(theme.space(Space::Sm))
                            .pt(theme.space(Space::Xs))
                            .child(foot),
                    );
                }

                refine_style(panel, &style)
            })
    }
}
