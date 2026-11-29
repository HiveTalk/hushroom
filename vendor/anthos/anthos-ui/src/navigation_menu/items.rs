use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct NavigationMenuTrigger {
    id: ElementId,
    label: SharedString,
    pub(super) is_open: Option<bool>,
    panel_width: f32,
    content: Option<AnyElement>,
    style: StyleRefinement,
    pub(super) on_trigger_hover: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_surface_hover: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_toggle: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl NavigationMenuTrigger {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            is_open: None,
            panel_width: 420.0,
            content: None,
            style: StyleRefinement::default(),
            on_trigger_hover: None,
            on_surface_hover: None,
            on_toggle: None,
        }
    }

    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = Some(is_open);
        self
    }

    pub fn panel_width(mut self, width: f32) -> Self {
        self.panel_width = width.max(200.0);
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for NavigationMenuTrigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let emit_open = open_ctrl.emitter(self.on_toggle);
        let next_open = !is_open;
        let emit_trigger = emit_open.clone();
        let trig_hover = self.on_trigger_hover;
        let surf_hover = self.on_surface_hover;

        let chevron = if is_open {
            Lucide::ChevronUp
        } else {
            Lucide::ChevronDown
        };

        let trigger = refine_style(
            div()
                .id(slot_id(&self.id, "trigger"))
                .flex()
                .items_center()
                .gap_1()
                .h(px(36.0))
                .px_3()
                .rounded(theme.radius_md())
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if is_open {
                    theme.accent_foreground
                } else {
                    theme.foreground
                })
                .bg(if is_open {
                    theme.accent.opacity(0.6)
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .when_some(trig_hover, |d, cb| {
                    d.on_hover(move |entered, win, app| cb(*entered, win, app))
                })
                .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                    cx.stop_propagation();
                    emit_trigger(next_open, window, cx);
                })
                .child(self.label)
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(chevron).size(px(12.0))),
                ),
            &self.style,
        );

        let has_content = self.content.is_some();
        let content = self.content;
        let viewport_w = f32::from(window.viewport_size().width);
        let pw = self.panel_width.min((viewport_w - 24.0).max(220.0));
        let surf_id = slot_id(&self.id, "surface");

        Popper::new(self.id)
            .open(is_open && has_content)
            .side(Side::Bottom)
            .align(Align::Start)
            .side_offset(px(6.0))
            .priority(68)
            .on_open_change_arc(Some(emit_open))
            .trigger(trigger)
            .content(move |_win, _app| {
                div()
                    .id(surf_id)
                    .w(px(pw))
                    .max_w_full()
                    .overflow_hidden()
                    .p_3()
                    .surface_popover(&theme)
                    .when_some(surf_hover, |d, cb| {
                        d.on_hover(move |entered, win, app| cb(*entered, win, app))
                    })
                    .children(content)
            })
    }
}

impl Styled for NavigationMenuTrigger {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Rich menu card item inside a [`NavigationMenuTrigger`] panel (`<ListItem />` in `shadcn/ui`).
#[derive(IntoElement)]
pub struct NavigationMenuContentItem {
    id: ElementId,
    title: SharedString,
    description: SharedString,
    style: StyleRefinement,
    on_click: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl NavigationMenuContentItem {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            style: StyleRefinement::default(),
            on_click: None,
        }
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for NavigationMenuContentItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for NavigationMenuContentItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on_click = self.on_click;

        let item = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .gap_1()
            .p_2p5()
            .rounded(theme.radius_sm())
            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
            .when_some(on_click, |d, cb| {
                d.on_click(move |ev, win, app| cb(ev, win, app))
            })
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(self.description),
            );

        refine_style(item, &self.style)
    }
}

#[derive(IntoElement)]
pub struct NavigationMenuLink {
    id: ElementId,
    label: SharedString,
    active: bool,
    style: StyleRefinement,
    on_click: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl NavigationMenuLink {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active: false,
            style: StyleRefinement::default(),
            on_click: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for NavigationMenuLink {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for NavigationMenuLink {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let mut link = div()
            .id(self.id)
            .flex()
            .items_center()
            .h(px(36.0))
            .px_3()
            .rounded(theme.radius_md())
            .text_sm()
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if self.active {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
            .child(self.label);

        if let Some(handler) = self.on_click {
            link = link.on_click(move |e, window, cx| handler(e, window, cx));
        }

        refine_style(link, &self.style)
    }
}
