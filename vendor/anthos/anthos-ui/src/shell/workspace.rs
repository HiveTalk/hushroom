use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, IntoElement, RenderOnce, StyleRefinement, Styled,
    Window,
};

/// Top-level window shell framing optional header chrome, sidebars, center stage, bottom dock, and status bar.
#[derive(IntoElement)]
pub struct WorkspaceShell {
    id: ElementId,
    style: StyleRefinement,
    top_bar: Option<AnyElement>,
    left_sidebar: Option<AnyElement>,
    center: Option<AnyElement>,
    right_inspector: Option<AnyElement>,
    bottom_dock: Option<AnyElement>,
    status_bar: Option<AnyElement>,
}

impl WorkspaceShell {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            top_bar: None,
            left_sidebar: None,
            center: None,
            right_inspector: None,
            bottom_dock: None,
            status_bar: None,
        }
    }

    pub fn top_bar(mut self, el: impl IntoElement) -> Self {
        self.top_bar = Some(el.into_any_element());
        self
    }

    pub fn left_sidebar(mut self, el: impl IntoElement) -> Self {
        self.left_sidebar = Some(el.into_any_element());
        self
    }

    pub fn center(mut self, el: impl IntoElement) -> Self {
        self.center = Some(el.into_any_element());
        self
    }

    pub fn right_inspector(mut self, el: impl IntoElement) -> Self {
        self.right_inspector = Some(el.into_any_element());
        self
    }

    pub fn bottom_dock(mut self, el: impl IntoElement) -> Self {
        self.bottom_dock = Some(el.into_any_element());
        self
    }

    pub fn status_bar(mut self, el: impl IntoElement) -> Self {
        self.status_bar = Some(el.into_any_element());
        self
    }
}

impl Styled for WorkspaceShell {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for WorkspaceShell {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let center_col = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(self.center),
            )
            .children(self.bottom_dock);

        let root = div()
            .id(self.id)
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .children(self.top_bar)
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .children(self.left_sidebar)
                    .child(center_col)
                    .children(self.right_inspector),
            )
            .children(self.status_bar);

        refine_style(root, &self.style)
    }
}
