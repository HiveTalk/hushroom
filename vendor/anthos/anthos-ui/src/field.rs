//! Field component matching shadcn/ui v4 form field composition.
//!
//! Provides layout and styling primitives to combine labels, controls, descriptions,
//! and validation error messages into accessible form fields:
//! - [`Field`]: The container for a single control and its labels/messages
//! - [`FieldLabel`]: The primary label for the control
//! - [`FieldDescription`]: Contextual help text below the control
//! - [`FieldError`]: Validation error message in destructive color
//! - [`FieldGroup`]: Groups multiple related fields with consistent vertical spacing
//! - [`FieldSet`]: Semantic fieldset with legend

use anthos_core::{refine_style, ActiveTheme, Space, WidgetStatus};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::typography::Text;

/// Layout orientation for a [`Field`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FieldOrientation {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(IntoElement)]
pub struct Field {
    id: Option<ElementId>,
    style: StyleRefinement,
    orientation: FieldOrientation,
    children: Vec<AnyElement>,
}

impl Field {
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            orientation: FieldOrientation::Vertical,
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn horizontal(mut self) -> Self {
        self.orientation = FieldOrientation::Horizontal;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Default for Field {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Field {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Field {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Field {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_horiz = self.orientation == FieldOrientation::Horizontal;

        let content = if is_horiz {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space(Space::Lg))
                .children(self.children)
        } else {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space(Space::Xs))
                .children(self.children)
        };

        if let Some(id) = self.id {
            refine_style(content.id(id), &self.style).into_any_element()
        } else {
            refine_style(content, &self.style).into_any_element()
        }
    }
}

#[derive(IntoElement)]
pub struct FieldLabel {
    style: StyleRefinement,
    text: SharedString,
    required: bool,
}

impl FieldLabel {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            text: text.into(),
            required: false,
        }
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }
}

impl Styled for FieldLabel {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for FieldLabel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        refine_style(
            div()
                .flex()
                .items_center()
                .gap(theme.space(Space::Xs))
                .child(Text::label(self.text))
                .when(self.required, |this| {
                    this.child(Text::label("*").destructive())
                }),
            &self.style,
        )
    }
}

#[derive(IntoElement)]
pub struct FieldDescription {
    style: StyleRefinement,
    text: SharedString,
}

impl FieldDescription {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            text: text.into(),
        }
    }
}

impl Styled for FieldDescription {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for FieldDescription {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut el = Text::caption(self.text).muted();
        *el.style() = self.style;
        el
    }
}

#[derive(IntoElement)]
pub struct FieldError {
    style: StyleRefinement,
    message: SharedString,
}

impl FieldError {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            message: message.into(),
        }
    }
}

impl Styled for FieldError {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for FieldError {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let status = WidgetStatus::idle().error(true);
        let mut el = Text::caption(self.message).weight(gpui::FontWeight::MEDIUM);
        if status.error {
            el = el.destructive();
        }
        *el.style() = self.style;
        el
    }
}

#[derive(IntoElement)]
pub struct FieldGroup {
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl FieldGroup {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Default for FieldGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for FieldGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for FieldGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FieldGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        refine_style(
            div()
                .flex()
                .flex_col()
                .gap(cx.theme().space(Space::Lg))
                .w_full()
                .min_w_0()
                .children(self.children),
            &self.style,
        )
    }
}

#[derive(IntoElement)]
pub struct FieldSet {
    style: StyleRefinement,
    legend: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl FieldSet {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            legend: None,
            children: Vec::new(),
        }
    }

    pub fn legend(mut self, legend: impl Into<SharedString>) -> Self {
        self.legend = Some(legend.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Default for FieldSet {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for FieldSet {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for FieldSet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FieldSet {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        refine_style(
            div()
                .flex()
                .flex_col()
                .gap(theme.space(Space::Lg))
                .w_full()
                .min_w_0()
                .when_some(self.legend, |d, legend| d.child(Text::title(legend)))
                .children(self.children),
            &self.style,
        )
    }
}
