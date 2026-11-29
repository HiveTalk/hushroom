//! ButtonGroup component grouping buttons with merged borders and concentric corners.

use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use gpui::{
    div, prelude::*, AnyElement, App, Axis, ElementId, IntoElement, ParentElement,
    RenderOnce, StyleRefinement, Styled, Window,
};

/// Groups adjacent action controls into a single connected bar with shared hairline borders.
#[derive(IntoElement)]
pub struct ButtonGroup {
    id: Option<ElementId>,
    style: StyleRefinement,
    axis: Axis,
    size: ControlSize,
    disabled: bool,
    children: Vec<AnyElement>,
}

impl ButtonGroup {
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            axis: Axis::Horizontal,
            size: ControlSize::Md,
            disabled: false,
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Sets layout orientation (`Horizontal` default or `Vertical`).
    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// Arranges buttons vertically.
    pub fn vertical(mut self) -> Self {
        self.axis = Axis::Vertical;
        self
    }

    /// Disables and visually mutes the grouped bar.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Default for ButtonGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for ButtonGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for ButtonGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for ButtonGroup {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl ParentElement for ButtonGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ButtonGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_vertical = self.axis == Axis::Vertical;
        let radius = match self.size {
            ControlSize::Xs | ControlSize::Sm => theme.radius_sm(),
            ControlSize::Md => theme.radius_md(),
            ControlSize::Lg => theme.radius_lg(),
        };

        let caller_sized = self.style.size.width.is_some() || self.style.flex_grow.is_some();
        let count = self.children.len();
        let mut row = div()
            .flex()
            .max_w_full()
            .when(is_vertical, |d| d.flex_col())
            .when(!is_vertical, |d| d.items_center())
            .rounded(radius)
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .bg(theme.input_surface())
            .elevation_xs()
            .disabled_style(self.disabled);

        for (idx, child) in self.children.into_iter().enumerate() {
            let is_last = idx + 1 == count;
            let cell = div()
                .flex()
                .min_w_0()
                .items_center()
                .when(!is_last && !is_vertical, |d| {
                    d.border_r_1().border_color(theme.border)
                })
                .when(!is_last && is_vertical, |d| {
                    d.border_b_1().border_color(theme.border)
                })
                .child(child);
            row = row.child(cell);
        }

        let styled = refine_style(row, &self.style);
        if let Some(id) = self.id {
            div()
                .id(id)
                .flex()
                .items_center()
                .max_w_full()
                .when(!caller_sized, |d| d.flex_shrink_0())
                .child(styled)
                .into_any_element()
        } else if caller_sized {
            styled.into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .max_w_full()
                .child(styled)
                .into_any_element()
        }
    }
}
