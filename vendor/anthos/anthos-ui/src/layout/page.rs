//! High-level page, section, and emphasis-enforced action bar primitives.

use anthos_base::resolve_viewport;
use anthos_core::{refine_style, ActiveTheme, Space};
use anthos_primitives::slot_id;
use anthos_scroll::{SmoothScrollState, SmoothScrollViewport};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, FontWeight, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

use crate::button::Button;
use crate::separator::Separator;

/// Responsive page scaffold handling measure, breakpoint padding, header, and optional scrolling.
#[derive(IntoElement)]
pub struct Page {
    id: ElementId,
    style: StyleRefinement,
    title: Option<SharedString>,
    eyebrow: Option<SharedString>,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
    max_width: Option<Pixels>,
    gap: Space,
    scrollable: bool,
    scroll_state: Option<Entity<SmoothScrollState>>,
    children: Vec<AnyElement>,
}

impl Page {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: None,
            eyebrow: None,
            description: None,
            actions: Vec::new(),
            max_width: Some(px(1080.0)),
            gap: Space::Xl,
            scrollable: true,
            scroll_state: None,
            children: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn eyebrow(mut self, eyebrow: impl Into<SharedString>) -> Self {
        self.eyebrow = Some(eyebrow.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn max_width(mut self, max_width: Option<Pixels>) -> Self {
        self.max_width = max_width;
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    pub fn scroll(mut self, state: &Entity<SmoothScrollState>) -> Self {
        self.scrollable = true;
        self.scroll_state = Some(state.clone());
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
}

impl Styled for Page {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Page {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Page {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = resolve_viewport(window, cx).class;
        let pad_x = if vp.is_compact() {
            theme.space(Space::Lg)
        } else if vp.is_medium() {
            theme.space(Space::Xl)
        } else {
            theme.space(Space::Xxl)
        };
        let pad_y = if vp.is_compact() {
            theme.space(Space::Lg)
        } else {
            theme.space(Space::Xl)
        };

        let mut inner = div()
            .w_full()
            .min_w_0()
            .when_some(self.max_width, |d, mw| d.max_w(mw))
            .px(pad_x)
            .py(pad_y)
            .flex()
            .flex_col()
            .gap(theme.space(self.gap));

        let has_hdr = self.title.is_some()
            || self.eyebrow.is_some()
            || self.description.is_some()
            || !self.actions.is_empty();
        if has_hdr {
            let mut txt = div().flex_1().min_w_0().flex().flex_col().gap(theme.space(Space::Xs));
            if let Some(eb) = self.eyebrow {
                txt = txt.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .child(eb),
                );
            }
            if let Some(t) = self.title {
                txt = txt.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(t),
                );
            }
            if let Some(desc) = self.description {
                txt = txt.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(desc),
                );
            }
            let hdr_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(theme.space(Space::Md))
                .child(txt)
                .when(!self.actions.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(theme.space(Space::Sm))
                            .children(self.actions),
                    )
                });
            inner = inner.child(hdr_row);
        }

        inner = inner.children(self.children);

        let body_wrap = div().w_full().min_w_0().flex().justify_center().child(inner);
        let root = if self.scrollable {
            let scroll_ent = self.scroll_state.unwrap_or_else(|| {
                window.use_keyed_state(slot_id(&self.id, "scroll"), cx, |_, _| {
                    SmoothScrollState::new()
                })
            });
            div()
                .id(self.id.clone())
                .size_full()
                .min_w_0()
                .child(SmoothScrollViewport::new(slot_id(&self.id, "viewport"), &scroll_ent).child(body_wrap))
        } else {
            div().id(self.id).w_full().min_w_0().child(body_wrap)
        };

        refine_style(root, &self.style)
    }
}

/// Titled content band inside a [`Page`] with optional trailing controls and bottom divider.
#[derive(IntoElement)]
pub struct Section {
    style: StyleRefinement,
    title: SharedString,
    description: Option<SharedString>,
    trailing: Option<AnyElement>,
    gap: Space,
    divider: bool,
    children: Vec<AnyElement>,
}

impl Section {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            title: title.into(),
            description: None,
            trailing: None,
            gap: Space::Md,
            divider: false,
            children: Vec::new(),
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn divider(mut self, divider: bool) -> Self {
        self.divider = divider;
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
}

impl Styled for Section {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Section {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Section {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let hdr = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap(theme.space(Space::Sm))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(self.title),
                    )
                    .when_some(self.description, |d, desc| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(desc),
                        )
                    }),
            )
            .when_some(self.trailing, |d, t| d.child(div().flex_shrink_0().child(t)));

        let out = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.space(self.gap))
            .child(hdr)
            .children(self.children)
            .when(self.divider, |d| d.child(Separator::horizontal()));

        refine_style(out, &self.style)
    }
}

/// Emphasis-enforced toolbar/footer action row allowing at most one primary commit button.
#[derive(IntoElement)]
pub struct ActionBar {
    id: ElementId,
    style: StyleRefinement,
    leading: Vec<AnyElement>,
    secondary: Vec<Button>,
    primary: Option<Button>,
}

impl ActionBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            leading: Vec::new(),
            secondary: Vec::new(),
            primary: None,
        }
    }

    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    /// Appends a secondary action button; automatically demotes `Default` primary styling to `Outline`.
    pub fn secondary(mut self, button: Button) -> Self {
        self.secondary.push(button.demote_default_to_outline());
        self
    }

    /// Sets the single primary commit button for this decision area.
    pub fn primary(mut self, button: Button) -> Self {
        self.primary = Some(button);
        self
    }
}

impl Styled for ActionBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ActionBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let gap = theme.space(Space::Sm);

        let has_leading = !self.leading.is_empty();
        let right = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(gap)
            .children(self.secondary)
            .when_some(self.primary, |d, p| d.child(p));

        let bar = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .when(has_leading, |d| d.justify_between())
            .when(!has_leading, |d| d.justify_end())
            .gap(gap)
            .when(has_leading, |d| {
                d.child(div().flex().flex_wrap().items_center().gap(gap).children(self.leading))
            })
            .child(right);

        refine_style(bar, &self.style)
    }
}
