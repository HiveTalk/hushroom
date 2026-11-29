use std::sync::Arc;

use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use anthos_ui::{Badge, BadgeVariant, Button, ButtonSize, ButtonVariant};
use gpui::{
    div, prelude::*, px, App, FocusHandle, FontWeight, KeyDownEvent, SharedString, Window,
};

use super::model::{
    format_branch_tree_label, step_branch_index, BranchNavigator, ConversationBranch,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_full_card(
    nav: BranchNavigator,
    cur_idx: usize,
    total: usize,
    active_branch: Option<ConversationBranch>,
    is_expanded: bool,
    is_focused: bool,
    focus: FocusHandle,
    stepper_pill: gpui::Div,
    emit_select: Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>,
    emit_expanded: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>,
    theme: &Theme,
) -> gpui::AnyElement {
    let outer_r = theme.radius_lg();
    let is_disabled = nav.disabled;
    let wrap = nav.wrap_around;
    let key_emit = emit_select.clone();

    let lineage_text = SharedString::from(format_branch_tree_label(
        nav.tree_depth,
        cur_idx,
        total,
        active_branch
            .as_ref()
            .map(|b| b.label.as_ref())
            .unwrap_or(""),
    ));

    let toggle_id = slot_id(&nav.id, "toggle_strip");
    let next_exp = !is_expanded;
    let ghost_hover = theme.ghost_hover();
    let fg = theme.foreground;
    let mut expand_btn = div()
        .id(toggle_id)
        .flex_shrink_0()
        .h(px(24.0))
        .px_2()
        .rounded(theme.radius_sm())
        .flex()
        .items_center()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground);

    if !is_disabled {
        expand_btn = expand_btn
            .hover(move |s| s.bg(ghost_hover).text_color(fg))
            .on_click(move |_, win, app| emit_expanded(next_exp, win, app));
    }

    expand_btn = expand_btn
        .child(if is_expanded {
            "Hide branches"
        } else {
            "Compare branches"
        })
        .child(
            div().flex_shrink_0().child(
                Icon::new(if is_expanded {
                    Lucide::ChevronUp
                } else {
                    Lucide::ChevronDown
                })
                .size(px(12.0))
                .color(theme.muted_foreground),
            ),
        );

    let fork_cb = nav.on_fork;
    let fork_label = nav.fork_label;
    let nav_id = nav.id;
    let fork_btn = nav.show_fork_button.then(|| {
        let btn = Button::new(slot_id(&nav_id, "card_fork"), fork_label)
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Outline)
            .icon(Lucide::Plus)
            .disabled(is_disabled);
        if let Some(cb) = fork_cb {
            btn.on_click(move |_, win, app| cb(win, app))
        } else {
            btn
        }
    });

    let mut header = div()
        .w_full()
        .min_w_0()
        .px_3p5()
        .py_2p5()
        .bg(theme.surface_sunken())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2();

    header = if is_expanded && !nav.branches.is_empty() {
        header
            .rounded_t_inner(outer_r)
            .border_b_1()
            .border_color(theme.border)
    } else {
        header.rounded_inner(outer_r)
    };

    header = header
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(stepper_pill)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.font_mono.clone())
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(lineage_text),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .child(expand_btn)
                .children(fork_btn),
        );

    let branches = nav.branches;
    let strip = (is_expanded && !branches.is_empty()).then(|| {
        let mut cards = Vec::with_capacity(branches.len());
        let ring = theme.ring;
        for (idx, br) in branches.into_iter().enumerate() {
            let card_id = child_id(&nav_id, "lineage_card", idx);
            let is_active = idx == cur_idx;
            let sel = emit_select.clone();

            let mut item = div()
                .id(card_id)
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1p5()
                .p_2p5()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(if is_active {
                    theme.primary.opacity(0.6)
                } else {
                    theme.border
                })
                .bg(if is_active {
                    theme.primary.opacity(0.10)
                } else {
                    theme.background.opacity(0.55)
                });

            if !is_disabled {
                item = item
                    .hover(move |s| s.border_color(ring))
                    .on_click(move |_, win, app| sel(idx, win, app));
            } else {
                item = item.cursor_not_allowed();
            }

            let top_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Badge::mono(format!("#{}", idx + 1)))
                        .when(br.is_pinned, |d| {
                            d.child(
                                div().flex_shrink_0().child(
                                    Icon::new(Lucide::Pin)
                                        .size(px(12.0))
                                        .color(theme.status_active()),
                                ),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(br.label),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(!br.model.is_empty(), |d| d.child(Badge::mono(br.model)))
                        .when(is_active, |d| {
                            d.child(
                                Badge::new("Active")
                                    .variant(BadgeVariant::Active)
                                    .dot(true),
                            )
                        }),
                );

            let preview_row = (!br.preview.is_empty()).then(|| {
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(br.preview)
            });

            let meta_row = (!br.timestamp.is_empty()).then(|| {
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(Lucide::Clock)
                                .size(px(11.0))
                                .color(theme.muted_foreground),
                        ),
                    )
                    .child(div().min_w_0().truncate().child(br.timestamp))
            });

            cards.push(
                item.child(top_row)
                    .children(preview_row)
                    .children(meta_row)
                    .into_any_element(),
            );
        }

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .children(cards)
    });

    let mut card = div()
        .id(nav_id)
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(outer_r)
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .shadow_sm()
        .focus_ring(theme, is_focused)
        .disabled_style(is_disabled);

    if !is_disabled {
        card = card
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                let k = ev.keystroke.key.as_str();
                if k == "left" && total > 1 {
                    app.stop_propagation();
                    let next = step_branch_index(cur_idx, total, -1, wrap);
                    if next != cur_idx {
                        key_emit(next, win, app);
                    }
                } else if k == "right" && total > 1 {
                    app.stop_propagation();
                    let next = step_branch_index(cur_idx, total, 1, wrap);
                    if next != cur_idx {
                        key_emit(next, win, app);
                    }
                }
            });
    }

    card.child(header).children(strip).into_any_element()
}
