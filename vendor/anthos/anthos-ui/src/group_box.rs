use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, FontWeight, IntoElement, ParentElement,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Surface treatment variants for [`GroupBox`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupBoxVariant {
    Normal,
    Fill,
    #[default]
    Outline,
}

/// Framed section container with optional title, description, body styles, and footer.
#[derive(IntoElement)]
pub struct GroupBox {
    id: Option<ElementId>,
    variant: GroupBoxVariant,
    title: Option<AnyElement>,
    description: Option<SharedString>,
    footer: Option<AnyElement>,
    style: StyleRefinement,
    title_style: StyleRefinement,
    content_style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl GroupBox {
    /// Creates an outlined group box.
    pub fn new() -> Self {
        Self {
            id: None,
            variant: GroupBoxVariant::Outline,
            title: None,
            description: None,
            footer: None,
            style: StyleRefinement::default(),
            title_style: StyleRefinement::default(),
            content_style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    /// Attaches an explicit element ID.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Sets the surface variant ([`GroupBoxVariant`]).
    pub fn variant(mut self, variant: GroupBoxVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Uses a borderless transparent group layout.
    pub fn normal(self) -> Self {
        self.variant(GroupBoxVariant::Normal)
    }

    /// Uses a softly tinted background fill.
    pub fn fill(self) -> Self {
        self.variant(GroupBoxVariant::Fill)
    }

    /// Uses a card background with hairline border.
    pub fn outline(self) -> Self {
        self.variant(GroupBoxVariant::Outline)
    }

    /// Sets the header title (accepts strings via `IntoElement` or custom elements).
    pub fn title(mut self, title: impl IntoElement) -> Self {
        self.title = Some(title.into_any_element());
        self
    }

    /// Sets optional muted helper copy beneath the title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets optional footer element rendered outside/below the main box surface.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// Refines the style of the title element.
    pub fn title_style(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.title_style = f(self.title_style);
        self
    }

    /// Refines the style of the content container.
    pub fn content_style(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.content_style = f(self.content_style);
        self
    }
}

impl Default for GroupBox {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for GroupBox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for GroupBox {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GroupBox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let body_base = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .when(self.variant == GroupBoxVariant::Outline, |d| {
                d.p_4()
                    .rounded(theme.control_radius(theme.radius_lg()))
                    .border_1()
                    .border_color(theme.effective_border())
                    .bg(theme.card_surface_bg())
            })
            .when(self.variant == GroupBoxVariant::Fill, |d| {
                d.p_4()
                    .rounded(theme.radius_lg())
                    .bg(theme.surface_sunken())
            })
            .children(self.children);

        let body = refine_style(body_base, &self.content_style);

        let has_header = self.title.is_some() || self.description.is_some();

        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .when(has_header, |d| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .when_some(self.title, |hdr, t| {
                            hdr.child(refine_style(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(t),
                                &self.title_style,
                            ))
                        })
                        .when_some(self.description, |hdr, desc| {
                            hdr.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(desc),
                            )
                        }),
                )
            })
            .child(body)
            .when_some(self.footer, |d, ft| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(ft),
                )
            });

        if let Some(id) = self.id {
            return refine_style(
                div().id(id).w_full().min_w_0().child(content),
                &self.style,
            )
            .into_any_element();
        }

        refine_style(content, &self.style).into_any_element()
    }
}
