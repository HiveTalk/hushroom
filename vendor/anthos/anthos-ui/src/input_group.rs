use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::button::{Button, ButtonSize, ButtonVariant};

/// Input group container combining inputs, addons, icons, and actions inside one crisp frame.
///
/// Honors `Theme::radius_md()`, `overflow_hidden()`, and concentric `1px` addon dividers so
/// rounded corners never clash with internal separator lines.
#[derive(IntoElement)]
pub struct InputGroup {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    disabled: bool,
    prefix: Option<SharedString>,
    suffix: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl InputGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            disabled: false,
            prefix: None,
            suffix: None,
            children: Vec::new(),
        }
    }

    /// Prepends a cleanly separated leading addon label respecting concentric inner corners.
    pub fn prefix(mut self, text: impl Into<SharedString>) -> Self {
        self.prefix = Some(text.into());
        self
    }

    /// Appends a cleanly separated trailing addon label respecting concentric inner corners.
    pub fn suffix(mut self, text: impl Into<SharedString>) -> Self {
        self.suffix = Some(text.into());
        self
    }

    /// Disables and dims the entire input group.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for InputGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for InputGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for InputGroup {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl ParentElement for InputGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for InputGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let radius = theme.radius_md();
        let h_px = px(self.size.height_px());
        let font_px = px(self.size.font_px());
        let has_addons = self.prefix.is_some() || self.suffix.is_some();

        let middle = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!has_addons, |d| d.px_2())
            .when(has_addons, |d| d.px_2p5())
            .flex()
            .items_center()
            .gap_1p5()
            .children(self.children);

        let root = div()
            .id(self.id)
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .h(h_px)
            .overflow_hidden()
            .rounded(radius)
            .border_1()
            .border_color(theme.input_border())
            .bg(theme.input_surface())
            .elevation_xs()
            .text_size(font_px)
            .text_color(theme.foreground)
            .disabled_style(self.disabled)
            .when_some(self.prefix, |d, pfx| {
                d.child(
                    div()
                        .h_full()
                        .flex_shrink_0()
                        .px_2p5()
                        .flex()
                        .items_center()
                        .rounded_l_inner(radius)
                        .bg(theme.surface_sunken())
                        .border_r_1()
                        .border_color(theme.border)
                        .text_color(theme.muted_foreground)
                        .child(pfx),
                )
            })
            .child(middle)
            .when_some(self.suffix, |d, sfx| {
                d.child(
                    div()
                        .h_full()
                        .flex_shrink_0()
                        .px_2p5()
                        .flex()
                        .items_center()
                        .rounded_r_inner(radius)
                        .bg(theme.surface_sunken())
                        .border_l_1()
                        .border_color(theme.border)
                        .text_color(theme.muted_foreground)
                        .child(sfx),
                )
            });

        refine_style(root, &self.style)
    }
}

/// Static text addon inside an input group (e.g. `https://` or `.com`).
#[derive(IntoElement)]
pub struct InputGroupText {
    style: StyleRefinement,
    text: SharedString,
}

impl InputGroupText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            text: text.into(),
        }
    }
}

impl Styled for InputGroupText {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for InputGroupText {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        refine_style(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(self.text),
            &self.style,
        )
    }
}

/// A compact icon addon inside an input group.
#[derive(IntoElement)]
pub struct InputGroupIcon {
    style: StyleRefinement,
    icon: Lucide,
}

impl InputGroupIcon {
    pub fn new(icon: Lucide) -> Self {
        Self {
            style: StyleRefinement::default(),
            icon,
        }
    }
}

impl Styled for InputGroupIcon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for InputGroupIcon {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        refine_style(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .text_color(theme.muted_foreground)
                .child(Icon::new(self.icon).size(px(15.0))),
            &self.style,
        )
    }
}

/// An embedded action button inside an input group.
#[derive(IntoElement)]
pub struct InputGroupButton {
    style: StyleRefinement,
    id: ElementId,
    label: SharedString,
    icon: Option<Lucide>,
    on_click: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl InputGroupButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            id: id.into(),
            label: label.into(),
            icon: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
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

impl Styled for InputGroupButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for InputGroupButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut btn = Button::new(self.id, self.label)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Sm);

        if let Some(icon) = self.icon {
            btn = btn.icon(icon);
        }

        if let Some(on_click) = self.on_click {
            btn = btn.on_click(move |e, window, cx| on_click(e, window, cx));
        }

        refine_style(btn, &self.style)
    }
}
