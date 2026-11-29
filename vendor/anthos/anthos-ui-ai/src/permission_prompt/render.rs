use std::sync::Arc;

use anthos_core::{is_focus_visible, ActiveTheme, StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use anthos_ui::{Badge, CodeBlock};
use gpui::{
    div, prelude::*, px, App, ElementId, FontWeight, IntoElement, KeyDownEvent, Pixels, RenderOnce,
    SharedString, Window,
};

use super::chrome::{infer_scope_icon, render_decision_button, render_header, ActionTone};
use super::prompt::PermissionPrompt;
use super::types::{PermissionDecision, PermissionRisk};

fn render_bottom_bar(
    prompt_id: &ElementId,
    tool_name: &SharedString,
    agent_name: &SharedString,
    risk: PermissionRisk,
    resolved: Option<PermissionDecision>,
    disabled: bool,
    outer_r: Pixels,
    theme: &Theme,
    pick_decision: &Arc<dyn Fn(PermissionDecision, &mut Window, &mut App) + 'static>,
) -> gpui::AnyElement {
    // 4. Flush bottom footer: either resolved banner or interactive HITL actions
    if let Some(decision) = resolved {
        let (banner_bg, banner_fg, banner_border) = if decision.is_approved() {
            (
                theme.status_success_surface(),
                theme.status_success(),
                theme.status_success().opacity(0.32),
            )
        } else {
            (
                theme
                    .destructive
                    .opacity(if theme.is_dark { 0.16 } else { 0.10 }),
                theme.destructive,
                theme.destructive.opacity(0.32),
            )
        };

        div()
            .id(slot_id(prompt_id, "resolved_banner"))
            .w_full()
            .min_w_0()
            .rounded_b_inner(outer_r)
            .px_4()
            .py_2p5()
            .border_t_1()
            .border_color(banner_border)
            .bg(banner_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Icon::new(decision.icon()).size(px(15.0)).color(banner_fg)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(banner_fg)
                            .flex_shrink_0()
                            .child(decision.banner_label()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(SharedString::from(format!(
                                "· {} ({})",
                                tool_name, agent_name
                            ))),
                    ),
            )
            .child(
                div().flex_shrink_0().child(Badge::mono(if decision.is_approved() {
                    "execution-permitted"
                } else {
                    "execution-blocked"
                })),
            )
            .into_any_element()
    } else {
        let allow_tone = if risk == PermissionRisk::Critical {
            ActionTone::CriticalApprove
        } else {
            ActionTone::Primary
        };

        div()
            .w_full()
            .min_w_0()
            .rounded_b_inner(outer_r)
            .px_4()
            .py_2p5()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.30))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(render_decision_button(
                child_id(prompt_id, "act", 0),
                PermissionDecision::Deny,
                ActionTone::Outline,
                disabled,
                theme,
                pick_decision.clone(),
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(render_decision_button(
                        child_id(prompt_id, "act", 1),
                        PermissionDecision::AllowSession,
                        ActionTone::Secondary,
                        disabled,
                        theme,
                        pick_decision.clone(),
                    ))
                    .child(render_decision_button(
                        child_id(prompt_id, "act", 2),
                        PermissionDecision::AllowOnce,
                        allow_tone,
                        disabled,
                        theme,
                        pick_decision.clone(),
                    )),
            )
            .into_any_element()
    }
}

impl RenderOnce for PermissionPrompt {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let outer_r = theme.radius_xl();

        let decision_state = Controllable::new(
            slot_id(&self.id, "decision"),
            self.controlled_decision,
            self.default_decision,
            window,
            cx,
        );
        let resolved = decision_state.get();

        let on_decide_cb = self.on_decide;
        let emit_opt = decision_state.emitter(on_decide_cb.map(|cb| {
            Arc::new(
                move |next: Option<PermissionDecision>, win: &mut Window, app: &mut App| {
                    if let Some(d) = next {
                        cb(d, win, app);
                    }
                },
            ) as Arc<dyn Fn(Option<PermissionDecision>, &mut Window, &mut App) + 'static>
        }));

        let pick_decision: Arc<dyn Fn(PermissionDecision, &mut Window, &mut App) + 'static> =
            Arc::new(move |d: PermissionDecision, win: &mut Window, app: &mut App| {
                emit_opt(Some(d), win, app);
            });

        let focus = window
            .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let is_focused = is_focus_visible(&focus, window);

        let (risk_tint_bg, risk_fg, card_border) = self.risk.accent_tokens(&theme);
        let disabled = self.disabled;

        let header = render_header(
            &self.tool_name,
            &self.agent_name,
            self.risk,
            risk_tint_bg,
            risk_fg,
            outer_r,
            &theme,
        );

        // 2. Scope & tool chip strip
        let scope_chip = self.target_scope.map(|scope| {
            let ic = self
                .scope_icon
                .unwrap_or_else(|| infer_scope_icon(scope.as_ref()));
            div()
                .max_w_full()
                .min_w_0()
                .px_2p5()
                .py_1()
                .rounded(theme.radius_sm())
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface_sunken())
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Icon::new(ic).size(px(12.0)).color(theme.muted_foreground)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Target:"),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .font_family(theme.font_mono.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .truncate()
                        .child(scope),
                )
        });

        let meta_row = div()
            .flex_row_bounded()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .px_2p5()
                    .py_1()
                    .rounded(theme.radius_sm())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface_sunken())
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(Lucide::Terminal)
                                .size(px(12.0))
                                .color(theme.muted_foreground),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.font_mono.clone())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(self.tool_name.clone()),
                    ),
            )
            .children(scope_chip);

        // 3. Syntax-highlighted / diff command preview block
        let preview_el = self.command_preview.map(|code| {
            let line_count = code.as_ref().lines().count();
            let mut cb = CodeBlock::new(slot_id(&self.id, "cmd_preview"), code)
                .compact(true)
                .line_numbers(line_count > 1)
                .unified_diff(self.preview_diff);
            if let Some(fname) = self.preview_filename {
                cb = cb.filename(fname);
            } else {
                cb = cb.filename(self.tool_name.clone());
            }
            if let Some(lang) = self.preview_lang {
                cb = cb.lang(lang);
            }
            cb
        });

        let body = div()
            .w_full()
            .min_w_0()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(meta_row)
            .children(self.rationale.map(|text| {
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(theme.muted_foreground)
                    .child(text)
            }))
            .children(preview_el);

        let bottom_bar = render_bottom_bar(
            &self.id,
            &self.tool_name,
            &self.agent_name,
            self.risk,
            resolved,
            disabled,
            outer_r,
            &theme,
            &pick_decision,
        );

        let is_pending = resolved.is_none() && !disabled;
        let key_pick = pick_decision;

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(outer_r)
            .border_1()
            .border_color(card_border)
            .bg(theme.card)
            .text_color(theme.card_foreground)
            .shadow_xs()
            .overflow_hidden()
            .focus_ring(&theme, is_focused)
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                if !is_pending {
                    return;
                }
                let next = match ev.keystroke.key.as_str() {
                    "y" | "enter" => Some(PermissionDecision::AllowOnce),
                    "a" => Some(PermissionDecision::AllowSession),
                    "n" | "escape" => Some(PermissionDecision::Deny),
                    _ => None,
                };
                if let Some(decision) = next {
                    app.stop_propagation();
                    key_pick(decision, win, app);
                }
            })
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .child(bottom_bar)
    }
}
