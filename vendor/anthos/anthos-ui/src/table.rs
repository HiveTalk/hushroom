use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable, StyledExt};
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

pub struct TableColumn {
    pub header: SharedString,
    pub width: Option<f32>,
}

pub struct TableRowData {
    pub cells: Vec<SharedString>,
}

#[derive(IntoElement)]
pub struct Table {
    id: ElementId,
    headers: Vec<SharedString>,
    rows: Vec<Vec<SharedString>>,
    caption: Option<SharedString>,
    size: ControlSize,
    style: StyleRefinement,
}

impl Table {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            headers: Vec::new(),
            rows: Vec::new(),
            caption: None,
            size: ControlSize::default(),
            style: StyleRefinement::default(),
        }
    }

    pub fn headers(mut self, headers: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.headers = headers.into_iter().map(|h| h.into()).collect();
        self
    }

    pub fn row(mut self, row: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.rows.push(row.into_iter().map(|c| c.into()).collect());
        self
    }

    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into());
        self
    }
}

impl Sizable for Table {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for Table {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Table {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let table_id = self.id.clone();
        let row_count = self.rows.len();
        let has_caption = self.caption.is_some();
        let outer_r = theme.radius_lg();
        let (cell_px, cell_py) = match self.size {
            ControlSize::Xs => (px(8.0), px(6.0)),
            ControlSize::Sm => (px(12.0), px(8.0)),
            ControlSize::Md => (px(16.0), px(12.0)),
            ControlSize::Lg => (px(20.0), px(14.0)),
        };

        let root = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .border_1()
            .border_color(theme.border)
            .rounded(outer_r)
            .overflow_hidden()
            .bg(theme.card)
            // Table Header Row
            .child(
                div()
                    .flex()
                    .w_full()
                    .rounded_t_inner(outer_r)
                    .bg(theme.muted.opacity(0.5))
                    .border_b_1()
                    .border_color(theme.border)
                    .children(self.headers.into_iter().map(|header| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(cell_px)
                            .py(cell_py)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(header)
                    })),
            )
            // Table Body Rows
            .children(self.rows.into_iter().enumerate().map(move |(idx, row)| {
                let border_b = idx > 0;
                let round_bottom = !has_caption && idx + 1 == row_count;
                let row_id = anthos_primitives::child_id(&table_id, "tr", idx);
                div()
                    .id(row_id)
                    .flex()
                    .w_full()
                    .when(border_b, |this| this.border_t_1().border_color(theme.border))
                    .when(round_bottom, |this| this.rounded_b_inner(outer_r))
                    .hover(|s| s.bg(theme.muted))
                    .children(row.into_iter().map(|cell| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(cell_px)
                            .py(cell_py)
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(cell)
                    }))
            }))
            // Caption
            .children(self.caption.map(|caption| {
                div()
                    .px(cell_px)
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(caption)
            }));

        refine_style(root, &self.style)
    }
}
