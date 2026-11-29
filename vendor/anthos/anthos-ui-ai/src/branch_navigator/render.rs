use std::sync::Arc;

use anthos_core::{is_focus_visible, ActiveTheme, StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use anthos_ui::{Badge, Button, ButtonSize, ButtonVariant};
use gpui::{
    div, prelude::*, px, App, ElementId, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    RenderOnce, SharedString, Window,
};

use super::full_card::render_full_card;
use super::model::{
    clamp_branch_index, format_branch_counter, step_branch_index, BranchNavigator,
    BranchNavigatorVariant, ConversationBranch,
};

#[allow(clippy::too_many_arguments)]
fn build_stepper_pill(
    nav_id: &ElementId,
    cur_idx: usize,
    total: usize,
    wrap_around: bool,
    disabled: bool,
    emit_select: &Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>,
    theme: &Theme,
) -> gpui::Div {
    let can_prev = !disabled && total > 1 && (wrap_around || cur_idx > 0);
    let can_next = !disabled && total > 1 && (wrap_around || cur_idx + 1 < total);
    let prev_target = step_branch_index(cur_idx, total, -1, wrap_around);
    let next_target = step_branch_index(cur_idx, total, 1, wrap_around);

    let counter_text = SharedString::from(format_branch_counter(cur_idx, total));

    let prev_emit = emit_select.clone();
    let next_emit = emit_select.clone();
    let prev_id = slot_id(nav_id, "step_prev");
    let next_id = slot_id(nav_id, "step_next");
    let ghost_hover = theme.ghost_hover();

    let mut prev_btn = div()
        .id(prev_id)
        .flex_shrink_0()
        .size(px(22.0))
        .rounded(theme.radius_xs())
        .flex()
        .items_center()
        .justify_center();
    if can_prev {
        prev_btn = prev_btn
            .hover(move |s| s.bg(ghost_hover))
            .on_click(move |_, win, app| prev_emit(prev_target, win, app));
    } else {
        prev_btn = prev_btn.opacity(0.4).cursor_not_allowed();
    }
    prev_btn = prev_btn.child(
        div().flex_shrink_0().child(
            Icon::new(Lucide::ChevronLeft)
                .size(px(13.0))
                .color(theme.foreground),
        ),
    );

    let mut next_btn = div()
        .id(next_id)
        .flex_shrink_0()
        .size(px(22.0))
        .rounded(theme.radius_xs())
        .flex()
        .items_center()
        .justify_center();
    if can_next {
        next_btn = next_btn
            .hover(move |s| s.bg(ghost_hover))
            .on_click(move |_, win, app| next_emit(next_target, win, app));
    } else {
        next_btn = next_btn.opacity(0.4).cursor_not_allowed();
    }
    next_btn = next_btn.child(
        div().flex_shrink_0().child(
            Icon::new(Lucide::ChevronRight)
                .size(px(13.0))
                .color(theme.foreground),
        ),
    );

    div()
        .flex_shrink_0()
        .h(px(26.0))
        .px_0p5()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .flex()
        .items_center()
        .gap_0p5()
        .child(prev_btn)
        .child(
            div()
                .flex_shrink_0()
                .px_1p5()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div().flex_shrink_0().child(
                        Icon::new(Lucide::GitBranch)
                            .size(px(11.0))
                            .color(theme.muted_foreground),
                    ),
                )
                .child(
                    div()
                        .font_family(theme.font_mono.clone())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(counter_text),
                ),
        )
        .child(next_btn)
}

#[allow(clippy::too_many_arguments)]
fn render_compact(
    nav: BranchNavigator,
    cur_idx: usize,
    total: usize,
    active_branch: Option<ConversationBranch>,
    is_focused: bool,
    focus: FocusHandle,
    stepper_pill: gpui::Div,
    emit_select: Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>,
    theme: &Theme,
) -> gpui::AnyElement {
    let is_disabled = nav.disabled;
    let wrap = nav.wrap_around;
    let key_emit = emit_select.clone();
    let accent = theme.accent;
    let accent_fg = theme.accent_foreground;

    let mut chips = Vec::with_capacity(nav.branches.len());
    for (idx, br) in nav.branches.iter().enumerate() {
        let chip_id = child_id(&nav.id, "compact_chip", idx);
        let is_active = idx == cur_idx;
        let sel = emit_select.clone();

        let mut chip = div()
            .id(chip_id)
            .flex_shrink_0()
            .max_w(px(168.0))
            .h(px(26.0))
            .px_2()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(if is_active {
                theme.primary.opacity(0.55)
            } else {
                theme.border
            })
            .bg(if is_active {
                theme.primary.opacity(0.14)
            } else {
                theme.card
            })
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(if is_active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(if is_active {
                theme.foreground
            } else {
                theme.muted_foreground
            });

        if !is_disabled {
            chip = chip
                .hover(move |s| s.bg(accent).text_color(accent_fg))
                .on_click(move |_, win, app| sel(idx, win, app));
        } else {
            chip = chip.cursor_not_allowed();
        }

        chip = chip
            .when(br.is_pinned, |d| {
                d.child(
                    div().flex_shrink_0().child(
                        Icon::new(Lucide::Pin)
                            .size(px(11.0))
                            .color(theme.status_active()),
                    ),
                )
            })
            .child(div().min_w_0().truncate().child(br.label.clone()));

        chips.push(chip.into_any_element());
    }

    let fork_cb = nav.on_fork;
    let fork_label = nav.fork_label;
    let nav_id = nav.id;
    let fork_btn = nav.show_fork_button.then(|| {
        let btn = Button::new(slot_id(&nav_id, "compact_fork"), fork_label)
            .size(ButtonSize::Xs)
            .variant(ButtonVariant::Ghost)
            .icon(Lucide::Plus)
            .disabled(is_disabled);
        if let Some(cb) = fork_cb {
            btn.on_click(move |_, win, app| cb(win, app))
        } else {
            btn
        }
    });

    let mut root = div()
        .id(nav_id)
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .rounded(theme.radius_md())
        .focus_ring(theme, is_focused)
        .disabled_style(is_disabled);

    if !is_disabled {
        root = root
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

    root.child(stepper_pill)
        .children(chips)
        .children(active_branch.and_then(|b| (!b.model.is_empty()).then(|| Badge::mono(b.model))))
        .children(fork_btn)
        .into_any_element()
}

impl RenderOnce for BranchNavigator {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.branches.len();

        let idx_state = Controllable::new(
            slot_id(&self.id, "active_idx"),
            self.active_index,
            self.default_index,
            window,
            cx,
        );
        let cur_idx = clamp_branch_index(idx_state.get(), total);
        let emit_select = idx_state.emitter(self.on_select.take());

        let exp_state = Controllable::new(
            slot_id(&self.id, "expanded"),
            self.expanded,
            self.default_expanded,
            window,
            cx,
        );
        let is_expanded = exp_state.get();
        let emit_expanded = exp_state.emitter(None);

        let focus = self.focus_handle.take().unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let active_branch = self.branches.get(cur_idx).cloned();

        // Build `< 2 / 4 >` stepper pill shared by both Compact and FullCard modes.
        let stepper_pill = build_stepper_pill(
            &self.id,
            cur_idx,
            total,
            self.wrap_around,
            self.disabled,
            &emit_select,
            &theme,
        );

        match self.variant {
            BranchNavigatorVariant::Compact => render_compact(
                self,
                cur_idx,
                total,
                active_branch,
                is_focused,
                focus,
                stepper_pill,
                emit_select,
                &theme,
            ),
            BranchNavigatorVariant::FullCard => render_full_card(
                self,
                cur_idx,
                total,
                active_branch,
                is_expanded,
                is_focused,
                focus,
                stepper_pill,
                emit_select,
                emit_expanded,
                &theme,
            ),
        }
    }
}
