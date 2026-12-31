//! Collapsible [`SidebarGroup`] section container and stateful [`SidebarTrigger`] button.

use std::sync::Arc;

use anthos_core::{motion, refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Collapse};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, Entity, FontWeight, IntoElement,
    ParentElement, Pixels, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

use super::state::SidebarState;

/// A section group inside the sidebar with optional label, trailing action, collapsible toggle,
/// and automatic icon-collapsed label suppression matching shadcn/ui v4.
#[derive(IntoElement)]
pub struct SidebarGroup {
    id: Option<ElementId>,
    style: StyleRefinement,
    label: Option<SharedString>,
    action: Option<AnyElement>,
    collapsible: bool,
    open: bool,
    icon_collapsed: bool,
    on_toggle: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    children: Vec<AnyElement>,
}

impl Default for SidebarGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarGroup {
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            label: None,
            action: None,
            collapsible: false,
            open: true,
            icon_collapsed: false,
            on_toggle: None,
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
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

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for SidebarGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for SidebarGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SidebarGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut group = div().w_full().min_w_0().flex().flex_col().gap_0p5();

        let base_id = self.id.clone().unwrap_or_else(|| {
            ElementId::Name(
                self.label
                    .clone()
                    .unwrap_or_else(|| SharedString::from("sb-group")),
            )
        });

        if !self.icon_collapsed && (self.label.is_some() || self.action.is_some()) {
            let hdr_id = base_id.clone();
            let mut hdr = div()
                .id(hdr_id)
                .w_full()
                .min_w_0()
                .px_2()
                .py_1()
                .rounded(theme.radius_sm())
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5();

            if self.collapsible {
                hdr = hdr.hover(|s| s.bg(theme.sidebar_accent.opacity(0.45)));
                if let Some(cb) = self.on_toggle {
                    hdr = hdr.on_click(move |ev, win, app| cb(ev, win, app));
                }
            }

            let mut left = div().flex_1().min_w_0().flex().items_center().gap_1();
            if self.collapsible {
                let chev = if self.open {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronRight
                };
                left = left.child(Icon::new(chev).size(px(11.5)).color(theme.muted_foreground));
            }
            if let Some(lbl) = self.label {
                left = left.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(lbl),
                );
            }
            hdr = hdr.child(left);
            if let Some(act) = self.action {
                hdr = hdr.child(div().flex_shrink_0().child(act));
            }
            group = group.child(hdr);
        }

        if self.collapsible && !self.icon_collapsed {
            let body = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .children(self.children);
            group = group.child(
                Collapse::new(slot_id(&base_id, "collapse"), self.open)
                    .spec(motion::collapse())
                    .child(body),
            );
        } else if self.open || self.icon_collapsed {
            group = group.children(self.children);
        }

        refine_style(group, &self.style)
    }
}

/// A sidebar collapse/expand trigger icon button (`PanelLeft`).
#[derive(IntoElement)]
pub struct SidebarTrigger {
    id: ElementId,
    style: StyleRefinement,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    box_size: Option<Pixels>,
    icon_size: Option<Pixels>,
    width: Option<Pixels>,
}

impl SidebarTrigger {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            on_click: None,
            box_size: None,
            icon_size: None,
            width: None,
        }
    }

    /// The box's height and width at once, over the 28px default.
    pub fn box_size(mut self, size: Pixels) -> Self {
        self.box_size = Some(size);
        self
    }

    /// The box's width apart from its height, for a target easier to hit.
    pub fn box_width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// The icon's size, over the 15px default.
    pub fn icon_size(mut self, size: Pixels) -> Self {
        self.icon_size = Some(size);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// Binds directly to an [`Entity<SidebarState>`], automatically toggling mobile drawer
    /// below breakpoint and desktop open/icon-collapsed above breakpoint.
    pub fn with_state(self, state: &Entity<SidebarState>) -> Self {
        let ent = state.clone();
        self.on_click(move |_, win, app| {
            let vp = anthos_base::resolve_viewport(win, app);
            ent.update(app, |st, cx| {
                st.toggle(vp.width_px < st.breakpoint_px);
                cx.notify();
            });
        })
    }
}

impl Styled for SidebarTrigger {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SidebarTrigger {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let box_size = self.box_size.unwrap_or(px(28.0));
        let mut btn = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label("Toggle Sidebar")
            .flex()
            .items_center()
            .justify_center()
            .h(box_size)
            .w(self.width.unwrap_or(box_size))
            .rounded(theme.radius_sm())
            .text_color(theme.muted_foreground)
            .hover(|s| {
                s.bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_accent_foreground)
            })
            .child(Icon::new(Lucide::PanelLeft).size(self.icon_size.unwrap_or(px(15.0))));

        if let Some(handler) = self.on_click {
            btn = btn.on_click(move |e, window, cx| handler(e, window, cx));
        }

        refine_style(btn, &self.style)
    }
}
