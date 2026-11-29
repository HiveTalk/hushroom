use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_primitives::child_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, UniformListScrollHandle, Window,
};

use super::VirtualList;

#[derive(Clone, Debug)]
pub struct VirtualTableColumn {
    pub header: SharedString,
    pub width: Option<Pixels>,
    pub flex: bool,
}

impl VirtualTableColumn {
    pub fn new(header: impl Into<SharedString>) -> Self {
        Self { header: header.into(), width: None, flex: true }
    }

    pub fn fixed(header: impl Into<SharedString>, width: Pixels) -> Self {
        Self { header: header.into(), width: Some(width), flex: false }
    }

    pub fn flex(header: impl Into<SharedString>) -> Self {
        Self::new(header)
    }
}

enum VirtualRowCells {
    Text(Arc<dyn Fn(usize, &mut Window, &mut App) -> Vec<SharedString> + 'static>),
    Elements(Arc<dyn Fn(usize, &mut Window, &mut App) -> Vec<AnyElement> + 'static>),
}

#[derive(IntoElement)]
pub struct VirtualTable {
    id: ElementId,
    row_count: usize,
    columns: Vec<VirtualTableColumn>,
    height: Pixels,
    row_height: Pixels,
    scroll_handle: Option<UniformListScrollHandle>,
    selected_row: Option<usize>,
    caption: Option<SharedString>,
    style: StyleRefinement,
    on_row_click: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    cells: VirtualRowCells,
}

impl VirtualTable {
    pub fn new(
        id: impl Into<ElementId>,
        row_count: usize,
        columns: impl IntoIterator<Item = VirtualTableColumn>,
        render_row: impl 'static + Fn(usize, &mut Window, &mut App) -> Vec<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            row_count,
            columns: columns.into_iter().collect(),
            height: px(360.0),
            row_height: px(36.0),
            scroll_handle: None,
            selected_row: None,
            caption: None,
            style: StyleRefinement::default(),
            on_row_click: None,
            cells: VirtualRowCells::Text(Arc::new(render_row)),
        }
    }

    pub fn with_cells(
        id: impl Into<ElementId>,
        row_count: usize,
        columns: impl IntoIterator<Item = VirtualTableColumn>,
        render_cells: impl 'static + Fn(usize, &mut Window, &mut App) -> Vec<AnyElement>,
    ) -> Self {
        Self {
            id: id.into(),
            row_count,
            columns: columns.into_iter().collect(),
            height: px(360.0),
            row_height: px(36.0),
            scroll_handle: None,
            selected_row: None,
            caption: None,
            style: StyleRefinement::default(),
            on_row_click: None,
            cells: VirtualRowCells::Elements(Arc::new(render_cells)),
        }
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    pub fn row_height(mut self, row_height: Pixels) -> Self {
        self.row_height = row_height;
        self
    }

    pub fn track_scroll(mut self, handle: &UniformListScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }

    pub fn selected_row(mut self, selected: Option<usize>) -> Self {
        self.selected_row = selected;
        self
    }

    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub fn on_row_click(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_row_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for VirtualTable {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

fn size_col_cell(cell: gpui::Div, col: &VirtualTableColumn) -> gpui::Div {
    match (col.width, col.flex) {
        (Some(w), false) => cell.w(w).flex_shrink_0(),
        (Some(w), true) => cell.min_w(w).flex_1(),
        (None, _) => cell.flex_1().min_w_0(),
    }
}

impl RenderOnce for VirtualTable {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let table_id = self.id.clone();
        let cols_for_rows = Arc::new(self.columns.clone());
        let row_height = self.row_height;
        let selected_row = self.selected_row;
        let on_click = self.on_row_click;
        let cells_fn = self.cells;

        let header = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(38.0))
            .rounded_t_inner(theme.radius_lg())
            .bg(theme.muted.opacity(0.5))
            .border_b_1()
            .border_color(theme.border)
            .children(self.columns.iter().map(|col| {
                size_col_cell(div(), col)
                    .px_4()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(col.header.clone())
            }));

        let row_fg = theme.foreground;
        let sel_bg = theme.accent;
        let hover_bg = theme.muted.opacity(0.55);
        let row_border = theme.border.opacity(0.6);

        let mut list = VirtualList::new(
            table_id.clone(),
            self.row_count,
            move |range, win, app| {
                range
                    .map(|row_ix| {
                        let row_id = child_id(&table_id, "vtr", row_ix);
                        let is_sel = selected_row == Some(row_ix);
                        let cell_nodes: Vec<AnyElement> = match &cells_fn {
                            VirtualRowCells::Text(f) => (f)(row_ix, win, app)
                                .into_iter()
                                .enumerate()
                                .map(|(ci, txt)| {
                                    let base = if let Some(col) = cols_for_rows.get(ci) {
                                        size_col_cell(div(), col)
                                    } else {
                                        div().flex_1().min_w_0()
                                    };
                                    base.px_4()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_sm()
                                        .text_color(row_fg)
                                        .child(txt)
                                        .into_any_element()
                                })
                                .collect(),
                            VirtualRowCells::Elements(f) => (f)(row_ix, win, app)
                                .into_iter()
                                .enumerate()
                                .map(|(ci, el)| {
                                    let base = if let Some(col) = cols_for_rows.get(ci) {
                                        size_col_cell(div(), col)
                                    } else {
                                        div().flex_1().min_w_0()
                                    };
                                    base.px_4()
                                        .flex()
                                        .items_center()
                                        .overflow_hidden()
                                        .child(el)
                                        .into_any_element()
                                })
                                .collect(),
                        };

                        let mut row = div()
                            .id(row_id)
                            .w_full()
                            .h(row_height)
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(row_border)
                            .when(is_sel, |d| d.bg(sel_bg))
                            .when(!is_sel, |d| d.hover(move |s| s.bg(hover_bg)))
                            .children(cell_nodes);

                        if let Some(ref cb) = on_click {
                            let cb = cb.clone();
                            row = row
                                .on_click(move |_, win, app| cb(row_ix, win, app));
                        }
                        row.into_any_element()
                    })
                    .collect::<Vec<AnyElement>>()
            },
        )
        .height(self.height)
        .header(header);

        if let Some(ref handle) = self.scroll_handle {
            list = list.track_scroll(handle);
        }
        if let Some(cap) = self.caption {
            list = list.footer(
                div()
                    .px_4()
                    .py_2()
                    .rounded_b_inner(theme.radius_lg())
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.25))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(cap),
            );
        }
        refine_style(list, &self.style)
    }
}
