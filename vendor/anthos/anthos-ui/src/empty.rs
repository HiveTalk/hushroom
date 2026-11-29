//! Empty state placeholder matching shadcn/ui.

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct EmptyState {
    id: Option<ElementId>,
    icon: Option<Lucide>,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
    style: StyleRefinement,
}

impl EmptyState {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            icon: None,
            title: title.into(),
            description: None,
            action: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl Styled for EmptyState {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let el = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_8()
            .text_center()
            .rounded(theme.radius_xl())
            .border_1()
            .border_dashed()
            .border_color(theme.border)
            .bg(theme.card)
            .gap_3()
            .children(self.icon.map(|ic| {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(48.0))
                    .rounded(theme.radius_full())
                    .bg(theme.muted)
                    .child(Icon::new(ic).size(px(24.0)).color(theme.muted_foreground))
            }))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .children(self.description.map(|desc| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .max_w(px(360.0))
                    .child(desc)
            }))
            .children(self.action.map(|act| div().mt_2().child(act)));

        if let Some(id) = self.id {
            refine_style(el.id(id), &self.style).into_any_element()
        } else {
            refine_style(el, &self.style).into_any_element()
        }
    }
}
