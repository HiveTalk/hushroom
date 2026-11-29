use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Sizable, StyledExt as _,
};
use gpui::{
    div, prelude::*, px, AnyElement, App, Axis, ElementId, IntoElement, ParentElement, RenderOnce,
    Role, SharedString, StyleRefinement, Styled, Window,
};

enum ToolbarEntry {
    Element(AnyElement),
    Sized(Box<dyn FnOnce(ControlSize) -> AnyElement>),
    Separator,
}

/// Visual hairline divider separating toolbar controls or groups.
#[derive(IntoElement)]
pub struct ToolbarSeparator {
    vertical: bool,
    style: StyleRefinement,
}

impl ToolbarSeparator {
    /// Creates a separator appropriate for a horizontal toolbar (vertical hairline).
    pub fn new() -> Self {
        Self {
            vertical: true,
            style: StyleRefinement::default(),
        }
    }

    /// Sets whether the separator line itself is vertical (`true`) or horizontal (`false`).
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
}

impl Default for ToolbarSeparator {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for ToolbarSeparator {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ToolbarSeparator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let line = if self.vertical {
            div().w(px(1.0)).h(px(18.0)).mx_0p5().bg(theme.border)
        } else {
            div().h(px(1.0)).w(px(18.0)).my_0p5().bg(theme.border)
        };
        refine_style(line.flex_shrink_0(), &self.style)
    }
}

/// Semantic cluster of related toolbar controls with an optional accessible label.
#[derive(IntoElement)]
pub struct ToolbarGroup {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    axis: Axis,
    label: Option<SharedString>,
    entries: Vec<ToolbarEntry>,
}

impl ToolbarGroup {
    /// Creates a new toolbar group with the given element ID.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Sm,
            axis: Axis::Horizontal,
            label: None,
            entries: Vec::new(),
        }
    }

    /// Sets the accessible label announced for this group.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Switches layout axis between horizontal (default) and vertical.
    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// Appends a [`Sizable`] child that inherits the group's control size.
    pub fn sized_child(mut self, child: impl Sizable + IntoElement + 'static) -> Self {
        self.entries.push(ToolbarEntry::Sized(Box::new(move |size| {
            child.with_control_size(size).into_any_element()
        })));
        self
    }

    /// Appends a separator inside the group.
    pub fn separator(mut self) -> Self {
        self.entries.push(ToolbarEntry::Separator);
        self
    }
}

impl Styled for ToolbarGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for ToolbarGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl ParentElement for ToolbarGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        for el in elements {
            self.entries.push(ToolbarEntry::Element(el));
        }
    }
}

impl RenderOnce for ToolbarGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let is_vertical = self.axis == Axis::Vertical;
        let mut root = div()
            .id(self.id)
            .role(Role::Group)
            .when_some(self.label, |d, lbl| d.aria_label(lbl))
            .flex()
            .when(is_vertical, |d| d.flex_col().items_stretch())
            .when(!is_vertical, |d| d.items_center())
            .gap_1();

        for entry in self.entries {
            let el = match entry {
                ToolbarEntry::Element(el) => el,
                ToolbarEntry::Sized(build) => build(self.size),
                ToolbarEntry::Separator => ToolbarSeparator::new()
                    .vertical(!is_vertical)
                    .into_any_element(),
            };
            root = root.child(el);
        }

        refine_style(root, &self.style)
    }
}

/// Elevated strip of command actions, groups, and separators with consistent spacing and sizing.
#[derive(IntoElement)]
pub struct Toolbar {
    id: ElementId,
    style: StyleRefinement,
    axis: Axis,
    size: ControlSize,
    entries: Vec<ToolbarEntry>,
}

impl Toolbar {
    /// Creates a horizontal toolbar anchored to `id`.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            axis: Axis::Horizontal,
            size: ControlSize::Sm,
            entries: Vec::new(),
        }
    }

    /// Sets horizontal or vertical orientation.
    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// Configures the toolbar in vertical orientation.
    pub fn vertical(mut self) -> Self {
        self.axis = Axis::Vertical;
        self
    }

    /// Adds a semantic [`ToolbarGroup`] propagating this toolbar's size and axis.
    pub fn group(mut self, group: ToolbarGroup) -> Self {
        let axis = self.axis;
        self.entries.push(ToolbarEntry::Sized(Box::new(move |size| {
            group.axis(axis).with_control_size(size).into_any_element()
        })));
        self
    }

    /// Appends a [`Sizable`] child that inherits the toolbar's control size.
    pub fn sized_child(mut self, child: impl Sizable + IntoElement + 'static) -> Self {
        self.entries.push(ToolbarEntry::Sized(Box::new(move |size| {
            child.with_control_size(size).into_any_element()
        })));
        self
    }

    /// Inserts a [`ToolbarSeparator`].
    pub fn separator(mut self) -> Self {
        self.entries.push(ToolbarEntry::Separator);
        self
    }
}

impl Styled for Toolbar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Toolbar {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl ParentElement for Toolbar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        for el in elements {
            self.entries.push(ToolbarEntry::Element(el));
        }
    }
}

impl RenderOnce for Toolbar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_vertical = self.axis == Axis::Vertical;

        let caller_sized = self.style.size.width.is_some() || self.style.flex_grow.is_some();
        let mut root = div()
            .id(self.id)
            .role(Role::Toolbar)
            .flex()
            .max_w_full()
            .overflow_hidden()
            .when(is_vertical, |d| d.flex_col().items_stretch().py_1().px_1())
            .when(!is_vertical, |d| d.flex_wrap().items_center().px_1p5().py_1())
            .gap_1()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .elevation_xs();

        for entry in self.entries {
            let el = match entry {
                ToolbarEntry::Element(el) => el,
                ToolbarEntry::Sized(build) => build(self.size),
                ToolbarEntry::Separator => ToolbarSeparator::new()
                    .vertical(!is_vertical)
                    .into_any_element(),
            };
            root = root.child(el);
        }

        let styled = refine_style(root, &self.style);
        if caller_sized || is_vertical {
            styled.into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .max_w_full()
                .child(styled)
                .into_any_element()
        }
    }
}
