use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable};
use gpui::{
    div, prelude::*, px, AnyElement, App, Axis, DefiniteLength, FontWeight, IntoElement,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Text or custom element value displayed inside a [`DescriptionList`].
#[derive(IntoElement)]
pub enum DescriptionText {
    Text(SharedString),
    Any(AnyElement),
}

impl From<&str> for DescriptionText {
    fn from(value: &str) -> Self {
        Self::Text(SharedString::from(value.to_string()))
    }
}

impl From<String> for DescriptionText {
    fn from(value: String) -> Self {
        Self::Text(SharedString::from(value))
    }
}

impl From<SharedString> for DescriptionText {
    fn from(value: SharedString) -> Self {
        Self::Text(value)
    }
}

impl DescriptionText {
    /// Wraps any element as a custom label or value cell.
    pub fn element(el: impl IntoElement) -> Self {
        Self::Any(el.into_any_element())
    }
}

impl RenderOnce for DescriptionText {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        match self {
            Self::Text(text) => div().child(text).into_any_element(),
            Self::Any(el) => el,
        }
    }
}

/// Entry within a [`DescriptionList`], either a keyed pair or a full-row divider.
pub enum DescriptionItem {
    Entry {
        label: DescriptionText,
        value: DescriptionText,
        span: usize,
    },
    Divider,
}

impl DescriptionItem {
    /// Creates a new key/value item with default column span of `1`.
    pub fn new(label: impl Into<DescriptionText>, value: impl Into<DescriptionText>) -> Self {
        Self::Entry {
            label: label.into(),
            value: value.into(),
            span: 1,
        }
    }

    /// Sets how many grid columns this entry occupies.
    pub fn span(mut self, span: usize) -> Self {
        if let Self::Entry { span: s, .. } = &mut self {
            *s = span.max(1);
        }
        self
    }
}

/// Structured key/value grid supporting horizontal or vertical cells, column spans, and borders.
#[derive(IntoElement)]
pub struct DescriptionList {
    style: StyleRefinement,
    items: Vec<DescriptionItem>,
    size: ControlSize,
    layout: Axis,
    label_width: DefiniteLength,
    bordered: bool,
    columns: usize,
}

impl DescriptionList {
    /// Creates a bordered 3-column horizontal description list.
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            items: Vec::new(),
            size: ControlSize::Md,
            layout: Axis::Horizontal,
            label_width: px(128.0).into(),
            bordered: true,
            columns: 3,
        }
    }

    /// Creates a horizontal key/value description list.
    pub fn horizontal() -> Self {
        Self::new().layout(Axis::Horizontal)
    }

    /// Creates a vertical (label stacked above value) description list.
    pub fn vertical() -> Self {
        Self::new().layout(Axis::Vertical)
    }

    /// Sets the arrangement within each entry cell.
    pub fn layout(mut self, layout: Axis) -> Self {
        self.layout = layout;
        self
    }

    /// Sets the number of columns per row (clamped `1..=6`).
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.clamp(1, 6);
        self
    }

    /// Enables or disables outer card borders and cell dividers.
    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    /// Sets label column width when `layout` is horizontal.
    pub fn label_width(mut self, width: impl Into<DefiniteLength>) -> Self {
        self.label_width = width.into();
        self
    }

    /// Adds a key/value entry with `span` column count.
    pub fn item(
        mut self,
        label: impl Into<DescriptionText>,
        value: impl Into<DescriptionText>,
        span: usize,
    ) -> Self {
        self.items
            .push(DescriptionItem::new(label, value).span(span));
        self
    }

    /// Adds a constructed [`DescriptionItem`].
    pub fn add_item(mut self, item: DescriptionItem) -> Self {
        self.items.push(item);
        self
    }

    /// Inserts a full-width horizontal divider row.
    pub fn divider(mut self) -> Self {
        self.items.push(DescriptionItem::Divider);
        self
    }
}

impl Default for DescriptionList {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for DescriptionList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for DescriptionList {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for DescriptionList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (pad_x, pad_y, font_px) = match self.size {
            ControlSize::Xs => (px(8.0), px(5.0), px(11.5)),
            ControlSize::Sm => (px(10.0), px(6.0), px(12.5)),
            ControlSize::Md => (px(12.0), px(8.0), px(13.5)),
            ControlSize::Lg => (px(16.0), px(10.0), px(14.5)),
        };

        let mut rows: Vec<Vec<(DescriptionText, DescriptionText, usize)>> = Vec::new();
        let mut cur_row: Vec<(DescriptionText, DescriptionText, usize)> = Vec::new();
        let mut cur_cols = 0usize;

        for item in self.items {
            match item {
                DescriptionItem::Divider => {
                    if !cur_row.is_empty() {
                        rows.push(cur_row);
                        cur_row = Vec::new();
                        cur_cols = 0;
                    }
                    rows.push(Vec::new());
                }
                DescriptionItem::Entry { label, value, span } => {
                    let clamped_span = span.min(self.columns);
                    if cur_cols + clamped_span > self.columns && !cur_row.is_empty() {
                        rows.push(cur_row);
                        cur_row = Vec::new();
                        cur_cols = 0;
                    }
                    cur_row.push((label, value, clamped_span));
                    cur_cols += clamped_span;
                }
            }
        }
        if !cur_row.is_empty() {
            rows.push(cur_row);
        }

        let mut container = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(self.bordered, |d| {
                d.rounded(theme.radius_md())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.card)
            });

        let row_count = rows.len();
        for (row_idx, row) in rows.into_iter().enumerate() {
            if row.is_empty() {
                container = container.child(div().w_full().h(px(1.0)).bg(theme.border));
                continue;
            }

            let is_last_row = row_idx + 1 == row_count;
            let mut row_el = div()
                .w_full()
                .min_w_0()
                .flex()
                .when(self.bordered && !is_last_row, |d| {
                    d.border_b_1().border_color(theme.border)
                });

            let cell_count = row.len();
            for (cell_idx, (label, value, _span)) in row.into_iter().enumerate() {
                let is_last_cell = cell_idx + 1 == cell_count;
                let cell = match self.layout {
                    Axis::Horizontal => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_stretch()
                        .when(self.bordered && !is_last_cell, |d| {
                            d.border_r_1().border_color(theme.border)
                        })
                        .child(
                            div()
                                .w(self.label_width)
                                .flex_shrink_0()
                                .px(pad_x)
                                .py(pad_y)
                                .text_size(font_px)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .when(self.bordered, |d| {
                                    d.bg(theme.muted.opacity(0.45))
                                        .border_r_1()
                                        .border_color(theme.border)
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(pad_x)
                                .py(pad_y)
                                .text_size(font_px)
                                .text_color(theme.foreground)
                                .child(value),
                        ),
                    Axis::Vertical => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .px(pad_x)
                        .py(pad_y)
                        .gap_1()
                        .when(self.bordered && !is_last_cell, |d| {
                            d.border_r_1().border_color(theme.border)
                        })
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(font_px)
                                .text_color(theme.foreground)
                                .child(value),
                        ),
                };
                row_el = row_el.child(cell);
            }
            container = container.child(row_el);
        }

        refine_style(container, &self.style)
    }
}
