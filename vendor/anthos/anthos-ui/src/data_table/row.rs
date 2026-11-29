use std::collections::BTreeSet;
use std::sync::Arc;

use anthos_core::{ControlSize, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, Align};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClipboardItem, ElementId, IntoElement, SharedString,
    Window,
};

use crate::badge::{Badge, BadgeVariant};
use crate::checkbox::Checkbox;
use crate::dropdown_menu::{DropdownMenu, DropdownMenuItem};
use crate::toast::toast_info;

use super::DataTableRow;

pub(super) struct DataRowParams<'a, S> {
    pub id: &'a ElementId,
    pub orig_idx: usize,
    pub row: DataTableRow,
    pub is_sel: bool,
    pub is_last: bool,
    pub size: ControlSize,
    pub cols_vis: [bool; 3],
    pub selected_ids: &'a BTreeSet<SharedString>,
    pub sel_setter: &'a S,
    pub on_toggle_row: &'a Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub theme: &'a Theme,
}

pub(super) fn render_data_table_row<S>(p: DataRowParams<'_, S>) -> AnyElement
where
    S: Fn(BTreeSet<SharedString>, &mut App) + Clone + 'static,
{
    let [show_status, show_email, show_amount] = p.cols_vis;
    let orig_idx = p.orig_idx;
    let row = p.row;
    let theme = p.theme;
    let row_key = row.id.clone();

    let row_el_id = child_id(p.id, "row", orig_idx);
    let check_el_id = child_id(p.id, "check", orig_idx);
    let action_el_id = child_id(p.id, "act", orig_idx);
    let action_btn_id = child_id(p.id, "act_btn", orig_idx);

    let set_one = p.sel_setter.clone();
    let cur_set = p.selected_ids.clone();
    let rk_cb = row_key;
    let ext_cb = p.on_toggle_row.clone();

    let cb = Checkbox::new(check_el_id)
        .checked(p.is_sel)
        .on_checked_change(move |checked, win, app| {
            let mut next = cur_set.clone();
            if checked {
                next.insert(rk_cb.clone());
            } else {
                next.remove(&rk_cb);
            }
            set_one(next, app);
            if let Some(ref h) = ext_cb {
                h(orig_idx, win, app);
            }
        });

    let status_variant = match row.status.as_ref() {
        "success" => BadgeVariant::Secondary,
        "failed" => BadgeVariant::Destructive,
        _ => BadgeVariant::Outline,
    };

    let copy_id = row.id;
    let email_for_toast = row.email.clone();
    let row_menu = DropdownMenu::new(action_el_id)
        .align(Align::End)
        .trigger(
            div()
                .id(action_btn_id)
                .flex()
                .items_center()
                .justify_center()
                .size_7()
                .rounded(theme.radius_sm())
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .child(Icon::new(Lucide::MoreHorizontal).size(px(15.0))),
        )
        .label("Actions")
        .item(
            DropdownMenuItem::new("Copy payment ID")
                .icon(Lucide::Copy)
                .on_click(move |_win, app| {
                    app.write_to_clipboard(ClipboardItem::new_string(copy_id.to_string()));
                    toast_info(
                        format!("Copied payment ID {}", copy_id),
                        None::<&str>,
                        app,
                    );
                }),
        )
        .separator()
        .item(
            DropdownMenuItem::new("View customer")
                .icon(Lucide::User)
                .on_click(move |_win, app| {
                    toast_info(
                        format!("Customer: {}", email_for_toast),
                        None::<&str>,
                        app,
                    );
                }),
        );

    let row_h = match p.size {
        ControlSize::Xs => px(32.0),
        ControlSize::Sm => px(38.0),
        ControlSize::Md => px(44.0),
        ControlSize::Lg => px(52.0),
    };

    div()
        .id(row_el_id)
        .flex()
        .items_center()
        .h(row_h)
        .px_4()
        .gap_3()
        .when(!p.is_last, |d| d.border_b_1().border_color(theme.border))
        .when(p.is_last, |d| {
            d.rounded_b(anthos_core::inner_radius(theme.radius_md()))
        })
        .text_sm()
        .text_color(theme.foreground)
        .when(p.is_sel, |d| d.bg(theme.muted.opacity(0.55)))
        .when(!p.is_sel, |d| d.hover(|s| s.bg(theme.muted.opacity(0.3))))
        .child(div().w_6().child(cb))
        .when(show_status, |d| {
            d.child(
                div()
                    .w(px(110.0))
                    .child(Badge::new(row.status).variant(status_variant)),
            )
        })
        .when(show_email, |d| d.child(div().flex_1().child(row.email)))
        .when(show_amount, |d| {
            d.child(
                div()
                    .w(px(110.0))
                    .text_right()
                    .font_family(theme.font_mono.clone())
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(format!("${:.2}", row.amount)),
            )
        })
        .child(div().w_8().flex().justify_end().child(row_menu))
        .into_any_element()
}
