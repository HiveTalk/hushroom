use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AlertVariant {
    Default,
    Destructive,
}

#[derive(IntoElement)]
pub struct Alert {
    id: Option<ElementId>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    variant: AlertVariant,
    icon: Option<Lucide>,
    closable: bool,
    style: StyleRefinement,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Alert {
    pub fn new() -> Self {
        Self {
            id: None,
            title: None,
            description: None,
            variant: AlertVariant::Default,
            icon: None,
            closable: false,
            style: StyleRefinement::default(),
            on_close: None,
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn default_variant() -> Self {
        Self::new()
    }

    pub fn destructive() -> Self {
        Self::new().variant(AlertVariant::Destructive)
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn variant(mut self, variant: AlertVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }
}

impl Default for Alert {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Alert {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Alert {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let (bg_color, border_color, title_color, desc_color, icon_color) = match self.variant {
            AlertVariant::Default => (
                theme.card,
                theme.border,
                theme.foreground,
                theme.muted_foreground,
                theme.foreground,
            ),
            AlertVariant::Destructive => (
                theme.destructive.opacity(0.07),
                theme.destructive.opacity(0.45),
                theme.destructive,
                theme.foreground.opacity(0.88),
                theme.destructive,
            ),
        };

        let on_close = self.on_close;
        let close_base_id = self
            .id
            .clone()
            .unwrap_or_else(|| ElementId::Name("alert".into()));
        let close_btn_id = anthos_primitives::slot_id(&close_base_id, "close");

        let content = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(self.title, |d, t| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(title_color)
                        .child(t),
                )
            })
            .when_some(self.description, |d, desc| {
                d.child(div().w_full().min_w_0().text_sm().text_color(desc_color).child(desc))
            });

        let root = div()
            .flex()
            .items_start()
            .gap_3()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .p_4()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(border_color)
            .bg(bg_color)
            .when_some(self.icon, |d, ic| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .mt(px(2.0))
                        .child(Icon::new(ic).size(px(16.0)).color(icon_color)),
                )
            })
            .child(content)
            .when(self.closable, |d| {
                d.child(
                    div()
                        .id(close_btn_id)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(22.0))
                        .rounded(theme.radius_sm())
                        .text_color(theme.muted_foreground)
                        .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                        .when_some(on_close, |b, cb| {
                            b.on_click(move |_ev, win, app| cb(win, app))
                        })
                        .child(Icon::new(Lucide::X).size(px(14.0))),
                )
            });

        let root = if let Some(id) = self.id {
            refine_style(root.id(id), &self.style).into_any_element()
        } else {
            refine_style(root, &self.style).into_any_element()
        };

        root
    }
}
