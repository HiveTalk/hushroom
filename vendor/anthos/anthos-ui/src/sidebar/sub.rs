//! Indented tree sub-navigation (`SidebarMenuSub`, `SidebarMenuSubButton`) and
//! contextual trailing actions (`SidebarMenuAction`, `SidebarGroupAction`).

use std::sync::Arc;

use anthos_core::{motion, refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Collapse, ControlSize};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement,
    ParentElement, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

/// Indented nested sub-menu with left hairline guide (`SidebarMenuSub` in shadcn/ui v4).
/// Automatically collapses to zero footprint when `icon_collapsed` is true.
#[derive(IntoElement)]
pub struct SidebarMenuSub {
    id: Option<ElementId>,
    style: StyleRefinement,
    open: bool,
    icon_collapsed: bool,
    children: Vec<AnyElement>,
}

impl Default for SidebarMenuSub {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarMenuSub {
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            open: true,
            icon_collapsed: false,
            children: Vec::new(),
        }
    }

    /// Optional ID enabling smooth height-and-opacity [`Collapse`] animation when toggling `.open(bool)`.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn icon_collapsed(mut self, collapsed: bool) -> Self {
        self.icon_collapsed = collapsed;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for SidebarMenuSub {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for SidebarMenuSub {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SidebarMenuSub {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.icon_collapsed {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let inner = refine_style(
            div()
                .w_full()
                .min_w_0()
                .pl_3p5()
                .pr_1()
                .py_0p5()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pl_2()
                        .border_l_1()
                        .border_color(theme.sidebar_border)
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(self.children),
                ),
            &self.style,
        );
        if let Some(id) = self.id {
            Collapse::new(slot_id(&id, "sub_collapse"), self.open)
                .spec(motion::collapse())
                .child(inner)
                .into_any_element()
        } else if self.open {
            inner.into_any_element()
        } else {
            div().into_any_element()
        }
    }
}

/// Nested item row inside [`SidebarMenuSub`] (`SidebarMenuSubButton` in shadcn/ui v4).
#[derive(IntoElement)]
pub struct SidebarMenuSubButton {
    id: ElementId,
    style: StyleRefinement,
    label: SharedString,
    icon: Option<Lucide>,
    badge: Option<SharedString>,
    active: bool,
    size: ControlSize,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl SidebarMenuSubButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            label: label.into(),
            icon: None,
            badge: None,
            active: false,
            size: ControlSize::Sm,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for SidebarMenuSubButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarMenuSubButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (h_px, text_px) = match self.size {
            ControlSize::Xs => (px(24.0), px(11.5)),
            ControlSize::Sm => (px(26.0), px(12.0)),
            ControlSize::Md | ControlSize::Lg => (px(28.0), px(13.0)),
        };

        let mut row = div()
            .id(self.id)
            .role(Role::Button)
            .aria_selected(self.active)
            .w_full()
            .min_w_0()
            .h(h_px)
            .px_2()
            .rounded(theme.radius_sm())
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .text_size(text_px)
            .when(self.active, |d| {
                d.bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_accent_foreground)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!self.active, |d| {
                d.text_color(theme.sidebar_foreground.opacity(0.80))
                    .hover(|s| {
                        s.bg(theme.sidebar_accent.opacity(0.6))
                            .text_color(theme.sidebar_accent_foreground)
                    })
            });

        if let Some(cb) = self.on_click {
            row = row.on_click(move |ev, win, app| cb(ev, win, app));
        }

        let mut left = div().flex_1().min_w_0().flex().items_center().gap_1p5();
        if let Some(ic) = self.icon {
            left = left.child(
                Icon::new(ic)
                    .size(px(12.5))
                    .color(if self.active {
                        theme.sidebar_accent_foreground
                    } else {
                        theme.muted_foreground
                    }),
            );
        }
        left = left.child(div().flex_1().min_w_0().truncate().child(self.label));
        row = row.child(left);

        if let Some(b) = self.badge {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .px_1()
                    .rounded(theme.radius_xs())
                    .bg(theme.secondary)
                    .font_family(theme.font_mono.clone())
                    .text_size(px(10.0))
                    .text_color(theme.secondary_foreground)
                    .child(b),
            );
        }

        refine_style(row, &self.style)
    }
}

/// Compact trailing icon button for a [`super::SidebarMenuButton`] or [`super::SidebarGroup`] header.
#[derive(IntoElement)]
pub struct SidebarMenuAction {
    id: ElementId,
    style: StyleRefinement,
    icon: Lucide,
    aria_label: SharedString,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl SidebarMenuAction {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Lucide,
        aria_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            icon,
            aria_label: aria_label.into(),
            on_click: None,
        }
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for SidebarMenuAction {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarMenuAction {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut btn = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.aria_label)
            .size(px(20.0))
            .flex_shrink_0()
            .rounded(theme.radius_xs())
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.muted_foreground)
            .hover(|s| {
                s.bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_accent_foreground)
            })
            .child(Icon::new(self.icon).size(px(12.0)));

        if let Some(cb) = self.on_click {
            btn = btn.on_click(move |ev, win, app| {
                app.stop_propagation();
                cb(ev, win, app);
            });
        }

        refine_style(btn, &self.style)
    }
}

/// Semantic alias for a trailing header action button inside [`super::SidebarGroup`]
/// matching shadcn/ui `SidebarGroupAction`.
pub type SidebarGroupAction = SidebarMenuAction;

/// Standalone aligned counter/tag pill matching shadcn/ui `SidebarMenuBadge`.
#[derive(IntoElement)]
pub struct SidebarMenuBadge {
    style: StyleRefinement,
    label: SharedString,
}

impl SidebarMenuBadge {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            label: label.into(),
        }
    }
}

impl Styled for SidebarMenuBadge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarMenuBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        refine_style(
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded(theme.radius_xs())
                .bg(theme.secondary)
                .font_family(theme.font_mono.clone())
                .text_xs()
                .text_color(theme.secondary_foreground)
                .child(self.label),
            &self.style,
        )
    }
}
