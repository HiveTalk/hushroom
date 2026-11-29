use std::collections::BTreeSet;

use anthos_core::Theme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Align};
use anthos_text::Input;
use gpui::{div, prelude::*, px, AnyElement, App, ElementId, Entity, IntoElement, SharedString, Window};

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::checkbox::{Checkbox, CheckedState};
use crate::dropdown_menu::{DropdownMenu, DropdownMenuItem};

use super::{SortColumn, SortDir};

pub(super) fn render_top_bar(
    id: &ElementId,
    filter_placeholder: SharedString,
    query: String,
    query_state: Entity<String>,
    page_state: Entity<usize>,
    vis_state: Entity<[bool; 3]>,
    [show_status, show_email, show_amount]: [bool; 3],
) -> AnyElement {
    let q_cell = query_state;
    let p_reset = page_state;
    let search_input = div().w(px(280.0)).child(
        Input::new(slot_id(id, "filter_input"))
            .placeholder(filter_placeholder)
            .value(query)
            .on_change(move |val, _win, app| {
                q_cell.update(app, |q, app| {
                    *q = val;
                    app.notify();
                });
                p_reset.update(app, |p, _| *p = 1);
            }),
    );

    let vis_s = vis_state.clone();
    let vis_e = vis_state.clone();
    let vis_a = vis_state;
    let columns_menu = DropdownMenu::new(slot_id(id, "cols_menu"))
        .align(Align::End)
        .trigger(
            Button::new(slot_id(id, "cols_btn"), "Columns")
                .variant(ButtonVariant::Outline)
                .size(ButtonSize::Sm)
                .icon(Lucide::Sliders),
        )
        .label("Toggle columns")
        .separator()
        .item({
            let mut it = DropdownMenuItem::new("Status").on_click(move |_win, app| {
                vis_s.update(app, |v, app| {
                    v[0] = !v[0];
                    app.notify();
                });
            });
            if show_status {
                it = it.icon(Lucide::Check);
            }
            it
        })
        .item({
            let mut it = DropdownMenuItem::new("Email").on_click(move |_win, app| {
                vis_e.update(app, |v, app| {
                    v[1] = !v[1];
                    app.notify();
                });
            });
            if show_email {
                it = it.icon(Lucide::Check);
            }
            it
        })
        .item({
            let mut it = DropdownMenuItem::new("Amount").on_click(move |_win, app| {
                vis_a.update(app, |v, app| {
                    v[2] = !v[2];
                    app.notify();
                });
            });
            if show_amount {
                it = it.icon(Lucide::Check);
            }
            it
        });

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .w_full()
        .child(search_input)
        .child(columns_menu)
        .into_any_element()
}

pub(super) fn render_header_row(
    id: &ElementId,
    theme: &Theme,
    [show_status, show_email, show_amount]: [bool; 3],
    current_sort: Option<(SortColumn, SortDir)>,
    sort_state: Entity<Option<(SortColumn, SortDir)>>,
    header_check_state: CheckedState,
    filtered_ids: Vec<SharedString>,
    selected_ids: BTreeSet<SharedString>,
    sel_setter: impl Fn(BTreeSet<SharedString>, &mut App) + Clone + 'static,
) -> AnyElement {
    let sort_icon_for = |col: SortColumn| match current_sort {
        Some((c, SortDir::Asc)) if c == col => Lucide::ArrowUp,
        Some((c, SortDir::Desc)) if c == col => Lucide::ArrowDown,
        _ => Lucide::ArrowUpDown,
    };

    let make_sort_toggle = |col: SortColumn| {
        let s_cell = sort_state.clone();
        move |_ev: &gpui::ClickEvent, _win: &mut Window, app: &mut App| {
            s_cell.update(app, |cur, app| {
                *cur = match *cur {
                    Some((c, SortDir::Asc)) if c == col => Some((col, SortDir::Desc)),
                    Some((c, SortDir::Desc)) if c == col => None,
                    _ => Some((col, SortDir::Asc)),
                };
                app.notify();
            });
        }
    };

    let all_checked = header_check_state == CheckedState::Checked;
    let header_cb = Checkbox::new(slot_id(id, "check_all"))
        .state(header_check_state)
        .on_checked_change(move |_, _win, app| {
            let mut next = selected_ids.clone();
            if all_checked {
                for fid in &filtered_ids {
                    next.remove(fid);
                }
            } else {
                for fid in &filtered_ids {
                    next.insert(fid.clone());
                }
            }
            sel_setter(next, app);
        });

    let fg = theme.foreground;
    div()
        .flex()
        .items_center()
        .h_10()
        .px_4()
        .gap_3()
        .rounded_t(anthos_core::inner_radius(theme.radius_md()))
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.35))
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(div().w_6().child(header_cb))
        .when(show_status, |d| {
            d.child(
                div()
                    .id(slot_id(id, "sort_status"))
                    .w(px(110.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .hover(move |s| s.text_color(fg))
                    .on_click(make_sort_toggle(SortColumn::Status))
                    .child("Status")
                    .child(Icon::new(sort_icon_for(SortColumn::Status)).size(px(12.0))),
            )
        })
        .when(show_email, |d| {
            d.child(
                div()
                    .id(slot_id(id, "sort_email"))
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .hover(move |s| s.text_color(fg))
                    .on_click(make_sort_toggle(SortColumn::Email))
                    .child("Email")
                    .child(Icon::new(sort_icon_for(SortColumn::Email)).size(px(12.0))),
            )
        })
        .when(show_amount, |d| {
            d.child(
                div()
                    .id(slot_id(id, "sort_amount"))
                    .w(px(110.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .hover(move |s| s.text_color(fg))
                    .on_click(make_sort_toggle(SortColumn::Amount))
                    .child("Amount")
                    .child(Icon::new(sort_icon_for(SortColumn::Amount)).size(px(12.0))),
            )
        })
        .child(div().w_8())
        .into_any_element()
}

pub(super) fn render_footer(
    id: &ElementId,
    theme: &Theme,
    page: usize,
    total_pages: usize,
    selected_filtered_count: usize,
    total_filtered: usize,
    page_state: Entity<usize>,
) -> AnyElement {
    let can_prev = page > 1;
    let can_next = page < total_pages;
    let p_prev = page_state.clone();
    let p_next = page_state;

    let prev_btn = Button::new(slot_id(id, "prev_page"), "Previous")
        .variant(ButtonVariant::Outline)
        .size(ButtonSize::Sm)
        .disabled(!can_prev)
        .on_click(move |_, _win, app| {
            p_prev.update(app, |p, app| {
                *p = p.saturating_sub(1).max(1);
                app.notify();
            });
        });

    let next_btn = Button::new(slot_id(id, "next_page"), "Next")
        .variant(ButtonVariant::Outline)
        .size(ButtonSize::Sm)
        .disabled(!can_next)
        .on_click(move |_, _win, app| {
            p_next.update(app, |p, app| {
                *p = (*p + 1).min(total_pages);
                app.notify();
            });
        });

    div()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .pt_1()
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "{selected_filtered_count} of {total_filtered} row(s) selected."
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(format!("Page {page} of {total_pages}")),
                )
                .child(div().flex().items_center().gap_2().child(prev_btn).child(next_btn)),
        )
        .into_any_element()
}
