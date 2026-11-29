use anthos_core::{ActiveTheme, StyledExt};
use gpui::{div, prelude::*, px, AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString, Window};

/// Card shell matching `shadcn/ui` v4 `ChartContainer` + `Card` header/footer anatomy.
#[derive(IntoElement)]
pub struct ChartContainer {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    header_trailing: Option<AnyElement>,
    footer: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl ChartContainer {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            header_trailing: None,
            footer: None,
            children: Vec::new(),
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn header_trailing(mut self, trailing: impl IntoElement) -> Self {
        self.header_trailing = Some(trailing.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl RenderOnce for ChartContainer {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let title_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(140.0))
            .gap_1()
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.card_foreground)
                    .child(self.title),
            )
            .children(self.description.map(|desc| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(desc)
            }));

        let header = div()
            .flex()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .items_start()
            .justify_between()
            .gap_3()
            .child(title_col)
            .children(
                self.header_trailing
                    .map(|trailing| div().max_w_full().min_w_0().flex_shrink_0().child(trailing)),
            );

        div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .p_6()
            .surface_card(&theme)
            .gap_5()
            .child(header)
            .children(self.children)
            .children(self.footer)
    }
}
