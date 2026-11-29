use std::sync::Arc;

use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{div, prelude::*, px, App, ElementId, FontWeight, Pixels, SharedString, Window};

use super::model::{PromptPreviewMode, PromptTemplateRole};

pub(super) fn render_role_pills(
    editor_id: &ElementId,
    active_role: PromptTemplateRole,
    disabled: bool,
    theme: &Theme,
    emit_role: Arc<dyn Fn(PromptTemplateRole, &mut Window, &mut App) + 'static>,
) -> gpui::Div {
    // Role selector pill strip (`System | Developer | User`)
    let mut role_pills = div()
        .flex_shrink_0()
        .p_0p5()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .flex()
        .items_center()
        .gap_0p5();

    for (idx, r) in PromptTemplateRole::ALL.into_iter().enumerate() {
        let pill_id = child_id(editor_id, "role_btn", idx);
        let is_active = r == active_role;
        let emit = emit_role.clone();
        let hover_bg = theme.ghost_hover();
        let hover_fg = theme.foreground;

        let mut pill = div()
            .id(pill_id)
            .flex_shrink_0()
            .h(px(24.0))
            .px_2()
            .rounded(theme.radius_sm())
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .font_weight(if is_active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .bg(if is_active {
                theme.primary
            } else {
                gpui::transparent_black()
            })
            .text_color(if is_active {
                theme.primary_foreground
            } else {
                theme.muted_foreground
            });

        if !disabled {
            pill = pill
                .when(!is_active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                })
                .on_click(move |_, win, app| emit(r, win, app));
        } else {
            pill = pill.cursor_not_allowed();
        }

        pill = pill
            .child(
                div().flex_shrink_0().child(
                    Icon::new(r.icon()).size(px(12.0)).color(if is_active {
                        theme.primary_foreground
                    } else {
                        theme.muted_foreground
                    }),
                ),
            )
            .child(r.label());

        role_pills = role_pills.child(pill);
    }

    role_pills
}

pub(super) fn render_mode_toggle(
    editor_id: &ElementId,
    active_mode: PromptPreviewMode,
    disabled: bool,
    theme: &Theme,
    emit_mode: Arc<dyn Fn(PromptPreviewMode, &mut Window, &mut App) + 'static>,
) -> gpui::Div {
    // Preview mode toggle (`Template | Rendered Output`)
    let mut mode_toggle = div()
        .flex_shrink_0()
        .p_0p5()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .flex()
        .items_center()
        .gap_0p5();

    for (idx, (m, ic)) in [
        (PromptPreviewMode::Template, Lucide::Code),
        (PromptPreviewMode::Rendered, Lucide::Eye),
    ]
    .into_iter()
    .enumerate()
    {
        let m_id = child_id(editor_id, "mode_btn", idx);
        let is_active = m == active_mode;
        let emit = emit_mode.clone();
        let hover_bg = theme.ghost_hover();
        let hover_fg = theme.foreground;

        let mut btn = div()
            .id(m_id)
            .flex_shrink_0()
            .h(px(24.0))
            .px_2p5()
            .rounded(theme.radius_sm())
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(if is_active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .bg(if is_active {
                theme.secondary
            } else {
                gpui::transparent_black()
            })
            .text_color(if is_active {
                theme.secondary_foreground
            } else {
                theme.muted_foreground
            });

        if !disabled {
            btn = btn
                .when(!is_active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                })
                .on_click(move |_, win, app| emit(m, win, app));
        } else {
            btn = btn.cursor_not_allowed();
        }

        btn = btn
            .child(
                div().flex_shrink_0().child(Icon::new(ic).size(px(12.0)).color(if is_active {
                    theme.secondary_foreground
                } else {
                    theme.muted_foreground
                })),
            )
            .child(m.label());

        mode_toggle = mode_toggle.child(btn);
    }

    mode_toggle
}

pub(super) fn render_footer(
    editor_id: &ElementId,
    detected_vars: &[String],
    active_pairs: &[(String, String)],
    selected_var: Option<SharedString>,
    is_disabled: bool,
    var_click: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    outer_r: Pixels,
    theme: &Theme,
) -> gpui::Div {
    // Footer: Detected variable bindings strip
    let footer_content = if detected_vars.is_empty() {
        div()
            .w_full()
            .min_w_0()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Insert {{variable_name}} tokens in the template to expose typed bindings.")
            .into_any_element()
    } else {
        let mut chips = Vec::with_capacity(detected_vars.len());
        for (idx, var_name) in detected_vars.iter().enumerate() {
            let chip_id = child_id(editor_id, "var_binding", idx);
            let bound_val = active_pairs
                .iter()
                .find(|(k, _)| k == var_name)
                .map(|(_, v)| v.clone());
            let is_selected = selected_var
                .as_ref()
                .is_some_and(|sv| sv.as_ref() == var_name.as_str());
            let is_bound = bound_val.is_some();

            let mut chip = div()
                .id(chip_id)
                .flex_shrink_0()
                .max_w(px(260.0))
                .h(px(28.0))
                .px_2p5()
                .rounded(theme.radius_md())
                .border_1()
                .border_color(if is_selected {
                    theme.ring
                } else if is_bound {
                    theme.border
                } else {
                    theme.status_warning().opacity(0.55)
                })
                .bg(if is_selected {
                    theme.primary.opacity(0.12)
                } else if is_bound {
                    theme.card
                } else {
                    theme.status_warning_surface()
                })
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs();

            if let Some(ref cb) = var_click {
                if !is_disabled {
                    let handler = cb.clone();
                    let name_owned = var_name.clone();
                    let ring_color = theme.ring;
                    chip = chip
                        .hover(move |s| s.border_color(ring_color))
                        .on_click(move |_, win, app| handler(name_owned.clone(), win, app));
                }
            }

            chip = chip
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_bound {
                            theme.status_active()
                        } else {
                            theme.status_warning()
                        })
                        .child(SharedString::from(format!("{{{{{var_name}}}}}")))
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .child("="),
                )
                .child(if let Some(val) = bound_val {
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(SharedString::from(val))
                        .into_any_element()
                } else {
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.status_warning())
                        .child("unbound")
                        .into_any_element()
                });

            chips.push(chip.into_any_element());
        }

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .children(chips)
            .into_any_element()
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .rounded_b_inner(outer_r)
        .bg(theme.surface_sunken())
        .border_t_1()
        .border_color(theme.border)
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(
                            div().flex_shrink_0().child(
                                Icon::new(Lucide::Braces)
                                    .size(px(13.0))
                                    .color(theme.muted_foreground),
                            ),
                        )
                        .child(SharedString::from(format!(
                            "Template Variables ({})",
                            detected_vars.len()
                        ))),
                ),
        )
        .child(footer_content)
}
