use anthos_core::{is_focus_visible, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use gpui::{
    div, prelude::*, px, App, ClickEvent, FontWeight, IntoElement, KeyDownEvent, RenderOnce,
    SharedString, Window,
};

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::progress::Progress;

use super::DropZone;

impl RenderOnce for DropZone {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_cell = window.use_keyed_state(slot_id(&self.id, "hover"), cx, |_, _| false);
        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = is_focus_visible(&focus, window);
        let is_hovered = *hover_cell.read(cx);
        let disabled = self.disabled;
        let highlighted = !disabled && (self.active || is_hovered);

        let browse_btn_cb = self.on_browse.clone();
        let browse_surface_cb = self.on_browse.clone();
        let browse_key_cb = self.on_browse;
        let hover_writer = hover_cell;
        let parent_id = self.id.clone();

        let mut browse_btn = Button::new(slot_id(&self.id, "browse"), self.browse_label)
            .variant(ButtonVariant::Outline)
            .size(ButtonSize::Sm)
            .icon(Lucide::FolderOpen)
            .disabled(disabled);
        if let Some(cb) = browse_btn_cb {
            browse_btn = browse_btn.on_click(move |ev, win, app| {
                app.stop_propagation();
                cb(ev, win, app);
            });
        }

        let surface = div()
            .id(slot_id(&self.id, "surface"))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_8()
            .gap_3()
            .rounded(theme.radius_xl())
            .border_1()
            .border_dashed()
            .border_color(if highlighted { theme.primary } else { theme.border })
            .bg(if highlighted {
                theme.primary.opacity(0.06)
            } else {
                theme.card
            })
            .track_focus(&focus)
            .focus_ring(&theme, is_focused)
            .disabled_style(disabled)
            .when(!disabled, |d| {
                d
                    .on_hover(move |hovered, _win, app| {
                        hover_writer.update(app, |v, cx| {
                            if *v != *hovered {
                                *v = *hovered;
                                cx.notify();
                            }
                        });
                    })
                    .when_some(browse_surface_cb, |el, cb| {
                        el.on_click(move |ev, win, app| cb(ev, win, app))
                    })
                    .when_some(browse_key_cb, |el, cb| {
                        el.on_key_down(move |ev: &KeyDownEvent, win, app| {
                            let k = ev.keystroke.key.as_str();
                            if k == "enter" || k == "space" {
                                app.stop_propagation();
                                cb(&ClickEvent::default(), win, app);
                            }
                        })
                    })
            })
            .child(
                div()
                    .size(px(48.0))
                    .rounded(theme.radius_full())
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if highlighted {
                        theme.primary.opacity(0.14)
                    } else {
                        theme.muted
                    })
                    .child(
                        Icon::new(Lucide::Upload).size(px(22.0)).color(if highlighted {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(self.title),
                    )
                    .children(self.subtitle.map(|sub| {
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(sub)
                    }))
                    .children(self.accept_hint.map(|hint| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground.opacity(0.85))
                            .child(hint)
                    })),
            )
            .child(div().mt_1().child(browse_btn));

        let on_rm = self.on_remove_item;
        let has_items = !self.items.is_empty();
        let queue_rows = self.items.into_iter().enumerate().map(|(idx, item)| {
            let rm_cb = on_rm.clone();
            let pct_opt = item
                .progress
                .map(|p| (if item.done { 1.0 } else { p.clamp(0.0, 1.0) }) * 100.0);
            let status_meta = if item.done {
                SharedString::from(format!("{} · Ready", item.size_label))
            } else if let Some(pct) = pct_opt {
                SharedString::from(format!("{} · {:.0}%", item.size_label, pct))
            } else {
                item.size_label
            };

            div()
                .id(child_id(&parent_id, "item", idx))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(theme.radius_lg())
                .border_1()
                .border_color(theme.border)
                .bg(theme.card)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .size(px(32.0))
                                .flex_shrink_0()
                                .rounded(theme.radius_md())
                                .bg(theme.muted)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if item.done {
                                    Icon::new(Lucide::CheckCircle2)
                                        .size(px(16.0))
                                        .color(theme.status_success())
                                } else {
                                    Icon::new(Lucide::FileText)
                                        .size(px(16.0))
                                        .color(theme.muted_foreground)
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(item.name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(status_meta),
                                ),
                        )
                        .when_some(rm_cb, |row, cb| {
                            row.child(
                                div()
                                    .id(child_id(&parent_id, "remove", idx))
                                    .size(px(26.0))
                                    .flex_shrink_0()
                                    .rounded(theme.radius_sm())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(theme.accent))
                                    .on_click(move |_ev, win, app| {
                                        app.stop_propagation();
                                        cb(idx, win, app);
                                    })
                                    .child(
                                        Icon::new(Lucide::X)
                                            .size(px(14.0))
                                            .color(theme.muted_foreground),
                                    ),
                            )
                        }),
                )
                .when_some(pct_opt, |card, pct| {
                    card.child(Progress::new(pct).id(child_id(&parent_id, "progress", idx)))
                })
        });

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(surface)
            .when(has_items, |d| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(queue_rows),
                )
            });

        refine_style(root, &self.style)
    }
}
