//! Interactive DataTable matching `shadcn/ui` v4 (`data-table-demo.tsx`).
//!
//! Combines live [`anthos_text::Input`] filtering, multi-column sorting, column
//! visibility toggling via [`DropdownMenu`], indeterminate Select-All [`Checkbox`],
//! per-row `⋯` action menus (with OS clipboard copy), and real page slicing.

mod chrome;
mod row;

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

use crate::checkbox::CheckedState;

use chrome::{render_footer, render_header_row, render_top_bar};
use row::{render_data_table_row, DataRowParams};

#[derive(Clone, Debug)]
pub struct DataTableRow {
    pub id: SharedString,
    pub status: SharedString,
    pub email: SharedString,
    pub amount: f32,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SortColumn {
    Status,
    Email,
    Amount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SortDir {
    Asc,
    Desc,
}

#[derive(IntoElement)]
pub struct DataTable {
    id: ElementId,
    rows: Vec<DataTableRow>,
    page_size: usize,
    filter_placeholder: SharedString,
    size: ControlSize,
    style: StyleRefinement,
    on_toggle_row: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl DataTable {
    pub fn new(id: impl Into<ElementId>, rows: Vec<DataTableRow>) -> Self {
        Self {
            id: id.into(),
            rows,
            page_size: 5,
            filter_placeholder: "Filter emails...".into(),
            size: ControlSize::default(),
            style: StyleRefinement::default(),
            on_toggle_row: None,
        }
    }

    pub fn page_size(mut self, size: usize) -> Self {
        self.page_size = size.max(1);
        self
    }

    pub fn filter_placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.filter_placeholder = text.into();
        self
    }

    pub fn on_toggle_row(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_row = Some(Arc::new(handler));
        self
    }
}

impl Sizable for DataTable {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for DataTable {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for DataTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        // 1. Live search query state
        let query_state =
            window.use_keyed_state(slot_id(&self.id, "query"), cx, |_, _| String::new());
        let query = query_state.read(cx).clone();

        // 2. Column visibility: [Status, Email, Amount]
        let vis_state =
            window.use_keyed_state(slot_id(&self.id, "col_vis"), cx, |_, _| [true, true, true]);
        let cols_vis = *vis_state.read(cx);

        // 3. Sort state: Option<(SortColumn, SortDir)>
        let sort_state = window.use_keyed_state(
            slot_id(&self.id, "sort"),
            cx,
            |_, _| None::<(SortColumn, SortDir)>,
        );
        let current_sort = *sort_state.read(cx);

        // 4. Selection set seeded from initial `row.selected`
        let initial_selected: BTreeSet<SharedString> = self
            .rows
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.id.clone())
            .collect();
        let sel_ctrl = Controllable::new(
            slot_id(&self.id, "selected_ids"),
            None,
            initial_selected,
            window,
            cx,
        );
        let selected_ids = sel_ctrl.get();
        let sel_setter = sel_ctrl.setter();

        // 5. Page index (1-based)
        let page_state = window.use_keyed_state(slot_id(&self.id, "page"), cx, |_, _| 1usize);

        // Filter rows
        let q_lower = query.trim().to_ascii_lowercase();
        let mut filtered: Vec<(usize, DataTableRow)> = self
            .rows
            .into_iter()
            .enumerate()
            .filter(|(_, r)| {
                if q_lower.is_empty() {
                    true
                } else {
                    r.email.as_ref().to_ascii_lowercase().contains(&q_lower)
                        || r.status.as_ref().to_ascii_lowercase().contains(&q_lower)
                        || r.id.as_ref().to_ascii_lowercase().contains(&q_lower)
                }
            })
            .collect();

        // Sort filtered rows
        if let Some((col, dir)) = current_sort {
            filtered.sort_by(|(_, a), (_, b)| {
                let ord = match col {
                    SortColumn::Status => a.status.as_ref().cmp(b.status.as_ref()),
                    SortColumn::Email => a
                        .email
                        .as_ref()
                        .to_ascii_lowercase()
                        .cmp(&b.email.as_ref().to_ascii_lowercase()),
                    SortColumn::Amount => a.amount.partial_cmp(&b.amount).unwrap_or(Ordering::Equal),
                };
                match dir {
                    SortDir::Asc => ord,
                    SortDir::Desc => ord.reverse(),
                }
            });
        }

        let total_filtered = filtered.len();
        let total_pages = ((total_filtered + self.page_size - 1) / self.page_size).max(1);
        let page = (*page_state.read(cx)).clamp(1, total_pages);

        let selected_filtered_count = filtered
            .iter()
            .filter(|(_, r)| selected_ids.contains(&r.id))
            .count();

        let header_check_state = if total_filtered == 0 || selected_filtered_count == 0 {
            CheckedState::Unchecked
        } else if selected_filtered_count == total_filtered {
            CheckedState::Checked
        } else {
            CheckedState::Indeterminate
        };

        let top_bar = render_top_bar(
            &self.id,
            self.filter_placeholder,
            query,
            query_state,
            page_state.clone(),
            vis_state,
            cols_vis,
        );

        let filtered_ids: Vec<SharedString> =
            filtered.iter().map(|(_, r)| r.id.clone()).collect();
        let header_row = render_header_row(
            &self.id,
            &theme,
            cols_vis,
            current_sort,
            sort_state,
            header_check_state,
            filtered_ids,
            selected_ids.clone(),
            sel_setter.clone(),
        );

        // Visible page slice
        let start = (page - 1) * self.page_size;
        let page_slice: Vec<(usize, DataTableRow)> = filtered
            .into_iter()
            .skip(start)
            .take(self.page_size)
            .collect();
        let slice_len = page_slice.len();

        let mut table_container = div()
            .w_full()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .child(header_row);

        if page_slice.is_empty() {
            table_container = table_container.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(96.0))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No matching results."),
            );
        } else {
            let on_toggle_ext = self.on_toggle_row.clone();
            for (vis_i, (orig_idx, row)) in page_slice.into_iter().enumerate() {
                let is_sel = selected_ids.contains(&row.id);
                let is_last = vis_i + 1 == slice_len;
                let tr = render_data_table_row(DataRowParams {
                    id: &self.id,
                    orig_idx,
                    row,
                    is_sel,
                    is_last,
                    size: self.size,
                    cols_vis,
                    selected_ids: &selected_ids,
                    sel_setter: &sel_setter,
                    on_toggle_row: &on_toggle_ext,
                    theme: &theme,
                });
                table_container = table_container.child(tr);
            }
        }

        let footer = render_footer(
            &self.id,
            &theme,
            page,
            total_pages,
            selected_filtered_count,
            total_filtered,
            page_state,
        );

        let root = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .gap_3()
            .child(top_bar)
            .child(table_container)
            .child(footer);

        refine_style(root, &self.style)
    }
}
