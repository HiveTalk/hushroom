use anthos_core::{is_focus_visible, refine_style, ActiveTheme, ControlSize, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{div, prelude::*, px, App, IntoElement, KeyDownEvent, RenderOnce, Window};

use super::{Calendar, SimpleDate};

impl RenderOnce for Calendar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let disabled = self.disabled;
        let (cell_px, nav_px) = match self.size {
            ControlSize::Xs => (px(24.0), px(22.0)),
            ControlSize::Sm => (px(28.0), px(24.0)),
            ControlSize::Md => (px(32.0), px(28.0)),
            ControlSize::Lg => (px(38.0), px(32.0)),
        };
        let cal_w = cell_px * 7.0 + px(44.0);

        let ym_ctrl = Controllable::new(
            slot_id(&self.id, "ym"),
            self.viewed_ym,
            self.default_ym,
            window,
            cx,
        );
        let (year, month) = ym_ctrl.get();
        let emit_ym = ym_ctrl.emitter(self.on_month_change);

        let single_ctrl = Controllable::new(
            slot_id(&self.id, "single"),
            self.selected_date,
            self.default_date,
            window,
            cx,
        );
        let active_single = single_ctrl.get();
        let single_setter = single_ctrl.setter();

        let range_ctrl = Controllable::new(
            slot_id(&self.id, "range"),
            self.selected_range,
            self.default_range,
            window,
            cx,
        );
        let active_range = range_ctrl.get();
        let range_setter = range_ctrl.setter();

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let prev_ym = SimpleDate::prev_month(year, month);
        let next_ym = SimpleDate::next_month(year, month);

        let emit_prev = emit_ym.clone();
        let legacy_prev = self.on_prev;
        let prev_btn = div()
            .id(slot_id(&self.id, "prev"))
            .flex()
            .items_center()
            .justify_center()
            .size(nav_px)
            .rounded(theme.radius_sm())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .when(!disabled, |d| {
                d
                    .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                    .on_click(move |_, win, app| {
                        emit_prev(prev_ym, win, app);
                        if let Some(ref cb) = legacy_prev {
                            cb(win, app);
                        }
                    })
            })
            .when(disabled, |d| d.cursor_not_allowed())
            .child(Icon::new(Lucide::ChevronLeft).size(px(14.0)));

        let emit_next = emit_ym.clone();
        let legacy_next = self.on_next;
        let next_btn = div()
            .id(slot_id(&self.id, "next"))
            .flex()
            .items_center()
            .justify_center()
            .size(nav_px)
            .rounded(theme.radius_sm())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .when(!disabled, |d| {
                d
                    .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                    .on_click(move |_, win, app| {
                        emit_next(next_ym, win, app);
                        if let Some(ref cb) = legacy_next {
                            cb(win, app);
                        }
                    })
            })
            .when(disabled, |d| d.cursor_not_allowed())
            .child(Icon::new(Lucide::ChevronRight).size(px(14.0)));

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .mb_3()
            .child(prev_btn)
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(format!("{} {}", SimpleDate::month_name(month), year)),
            )
            .child(next_btn);

        let weekdays = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
        let mut weekdays_row = div().flex().items_center().justify_between().mb_1();
        for day_name in weekdays {
            weekdays_row = weekdays_row.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(cell_px)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(day_name),
            );
        }

        let first_wday = SimpleDate::weekday(year, month, 1);
        let dim = SimpleDate::days_in_month(year, month);
        let prev_dim = SimpleDate::days_in_month(prev_ym.0, prev_ym.1);
        let total_cells = 42u32; // Consistent 6-week shadcn/ui calendar grid (no height jump on month switch)

        let on_sel_date = self.on_select_date;
        let on_sel_range = self.on_select_range;
        let on_sel_day = self.on_select_day;
        let is_range_mode = self.range_mode;

        // Keyboard arrow navigation handler
        let single_k = single_setter.clone();
        let ym_k = emit_ym.clone();
        let on_date_k = on_sel_date.clone();
        let focus_for_click = focus.clone();

        let mut root = div()
            .id(self.id.clone())
            .flex()
            .flex_col()
            .w(cal_w)
            .p_3()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .disabled_style(disabled)
            .focus_ring(&theme, is_focused && !disabled)
            .when(!disabled, |d| {
                d.track_focus(&focus).on_key_down(move |ev: &KeyDownEvent, win, app| {
                    if is_range_mode {
                        return;
                    }
                    let delta = match ev.keystroke.key.as_str() {
                        "left" => Some(-1),
                        "right" => Some(1),
                        "up" => Some(-7),
                        "down" => Some(7),
                        _ => None,
                    };
                    if let Some(d) = delta {
                        app.stop_propagation();
                        let base = active_single.unwrap_or_else(|| SimpleDate::new(year, month, 1));
                        let next = base.add_days(d);
                        single_k(Some(next), app);
                        if (next.year, next.month) != (year, month) {
                            ym_k((next.year, next.month), win, app);
                        }
                        if let Some(ref cb) = on_date_k {
                            cb(next, win, app);
                        }
                    }
                })
            })
            .child(header)
            .child(weekdays_row);

        for row_idx in 0..6u32 {
            let mut row = div().flex().items_center().justify_between().mt_0p5();

            for col_idx in 0..7u32 {
                let slot_idx = row_idx * 7 + col_idx;
                let (cell_date, is_outside) = if slot_idx < first_wday {
                    let d = prev_dim - (first_wday - 1 - slot_idx);
                    (SimpleDate::new(prev_ym.0, prev_ym.1, d as u8), true)
                } else if slot_idx >= first_wday + dim {
                    let d = slot_idx - (first_wday + dim) + 1;
                    (SimpleDate::new(next_ym.0, next_ym.1, d as u8), true)
                } else {
                    let d = slot_idx - first_wday + 1;
                    (SimpleDate::new(year, month, d as u8), false)
                };

                if is_outside && !self.show_outside_days {
                    row = row.child(div().size(cell_px));
                    continue;
                }

                let is_today = self.today == Some(cell_date);
                let is_selected_cap = if is_range_mode {
                    active_range.start == Some(cell_date) || active_range.end == Some(cell_date)
                } else {
                    active_single == Some(cell_date)
                };
                let is_in_range_band =
                    is_range_mode && active_range.contains(cell_date) && !is_selected_cap;

                let cell_id = child_id(&self.id, "slot", slot_idx as usize);
                let mut cell = div()
                    .id(cell_id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(cell_px)
                    .text_sm()
                    .when(disabled, |d| d.cursor_not_allowed());

                if is_in_range_band {
                    cell = cell
                        .rounded(px(0.0))
                        .bg(theme.accent)
                        .text_color(theme.accent_foreground);
                } else if is_selected_cap {
                    cell = cell
                        .rounded(theme.radius_sm())
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .font_weight(gpui::FontWeight::MEDIUM);
                } else if is_today {
                    cell = cell
                        .rounded(theme.radius_sm())
                        .bg(theme.accent)
                        .text_color(theme.accent_foreground)
                        .font_weight(gpui::FontWeight::MEDIUM);
                } else if is_outside {
                    cell = cell
                        .rounded(theme.radius_sm())
                        .text_color(theme.muted_foreground.opacity(0.45))
                        .when(!disabled, |d| {
                            d.hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                        });
                } else {
                    cell = cell
                        .rounded(theme.radius_sm())
                        .text_color(theme.foreground)
                        .when(!disabled, |d| {
                            d.hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                        });
                }

                let single_set = single_setter.clone();
                let range_set = range_setter.clone();
                let emit_ym_jump = emit_ym.clone();
                let cb_date = on_sel_date.clone();
                let cb_range = on_sel_range.clone();
                let cb_day = on_sel_day.clone();
                let f_click = focus_for_click.clone();

                cell = cell
                    .when(!disabled, |d| {
                        d.on_click(move |_, win, app| {
                            win.focus(&f_click, app);
                            if is_outside {
                                emit_ym_jump((cell_date.year, cell_date.month), win, app);
                            }
                            if is_range_mode {
                                let next_r = active_range.step_select(cell_date);
                                range_set(next_r, app);
                                if let Some(ref cb) = cb_range {
                                    cb(next_r, win, app);
                                }
                            } else {
                                single_set(Some(cell_date), app);
                                if let Some(ref cb) = cb_date {
                                    cb(cell_date, win, app);
                                }
                                if let Some(ref cb) = cb_day {
                                    cb(cell_date.day as u32, win, app);
                                }
                            }
                        })
                    })
                    .child(cell_date.day.to_string());

                row = row.child(cell);
            }

            let _ = total_cells;
            root = root.child(row);
        }

        refine_style(root, &self.style)
    }
}
