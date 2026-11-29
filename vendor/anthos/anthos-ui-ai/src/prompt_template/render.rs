use std::ops::Range;

use anthos_core::{ActiveTheme, StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable};
use anthos_ui::{toast_info, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Textarea};
use gpui::{
    div, prelude::*, px, App, ClipboardItem, FontWeight, HighlightStyle, IntoElement, RenderOnce,
    SharedString, StyledText, Window,
};

use super::chrome::{render_footer, render_mode_toggle, render_role_pills};
use super::model::{PromptPreviewMode, PromptTemplateEditor, TemplateSegment};
use super::parser::{
    estimate_prompt_tokens, extract_template_variables, parse_template_segments,
    render_prompt_template,
};

fn render_highlighted_text(
    source_text: &str,
    active_pairs: &[(String, String)],
    theme: &Theme,
) -> Vec<gpui::AnyElement> {
    let mut line_views = Vec::new();
    for raw_line in source_text.split('\n') {
        let clean = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if clean.is_empty() {
            line_views.push(div().min_h(px(20.0)).into_any_element());
            continue;
        }
        let segs = parse_template_segments(clean);
        let mut line_str = String::with_capacity(clean.len());
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for seg in segs {
            match seg {
                TemplateSegment::Literal(lit) => {
                    line_str.push_str(&lit);
                }
                TemplateSegment::Variable { raw, name } => {
                    let start = line_str.len();
                    line_str.push_str(&raw);
                    let end = line_str.len();
                    let is_bound = active_pairs.iter().any(|(k, _)| k == &name);
                    let (fg, bg) = if is_bound {
                        (theme.status_active(), theme.status_active_surface())
                    } else {
                        (theme.status_warning(), theme.status_warning_surface())
                    };
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(fg),
                            background_color: Some(bg),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        let shared = SharedString::from(line_str);
        let styled = if highlights.is_empty() {
            StyledText::new(shared)
        } else {
            StyledText::new(shared).with_highlights(highlights)
        };
        line_views.push(
            div()
                .w_full()
                .min_w_0()
                .text_sm()
                .line_height(px(22.0))
                .text_color(theme.foreground)
                .child(styled)
                .into_any_element(),
        );
    }
    line_views
}

impl RenderOnce for PromptTemplateEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let outer_r = theme.radius_xl();

        let role_state = Controllable::new(
            slot_id(&self.id, "role"),
            self.role,
            self.default_role,
            window,
            cx,
        );
        let active_role = role_state.get();
        let emit_role = role_state.emitter(self.on_role_change);

        let mode_state = Controllable::new(
            slot_id(&self.id, "preview_mode"),
            self.preview_mode,
            self.default_preview_mode,
            window,
            cx,
        );
        let active_mode = mode_state.get();
        let emit_mode = mode_state.emitter(self.on_preview_mode_change);

        let effective_template: String = if let Some(ref input_entity) = self.template_input {
            input_entity.read(cx).content.to_string()
        } else {
            self.template.to_string()
        };

        let detected_vars = extract_template_variables(&effective_template);
        let active_pairs: Vec<(String, String)> = self
            .bindings
            .iter()
            .filter(|b| b.is_bound())
            .map(|b| (b.name.trim().to_string(), b.value.to_string()))
            .collect();

        let missing_count = detected_vars
            .iter()
            .filter(|v| !active_pairs.iter().any(|(k, _)| k == *v))
            .count();

        let compiled_output = render_prompt_template(&effective_template, &active_pairs);
        let token_target = match active_mode {
            PromptPreviewMode::Template => &effective_template,
            PromptPreviewMode::Rendered => &compiled_output,
        };
        let est_tokens = estimate_prompt_tokens(token_target);

        let role_pills =
            render_role_pills(&self.id, active_role, self.disabled, &theme, emit_role);
        let mode_toggle =
            render_mode_toggle(&self.id, active_mode, self.disabled, &theme, emit_mode);

        let status_badge = if detected_vars.is_empty() {
            Badge::new("Static Prompt").variant(BadgeVariant::Outline)
        } else if missing_count > 0 {
            Badge::new(format!("{missing_count} unbound"))
                .variant(BadgeVariant::Warning)
                .dot(true)
        } else {
            Badge::new("All bound")
                .variant(BadgeVariant::Success)
                .dot(true)
        };

        let header = div()
            .w_full()
            .min_w_0()
            .px_4()
            .py_2p5()
            .rounded_t_inner(outer_r)
            .bg(theme.surface_sunken())
            .border_b_1()
            .border_color(theme.border)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(role_pills)
                    .when_some(self.title, |d, t| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(t),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(status_badge)
                    .child(Badge::mono(format!("~{est_tokens} tok")))
                    .child(mode_toggle),
            );

        let body = match active_mode {
            PromptPreviewMode::Template => {
                let highlighted_lines =
                    render_highlighted_text(&effective_template, &active_pairs, &theme);
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .when_some(self.template_input, |d, state_entity| {
                        d.child(
                            Textarea::new(slot_id(&self.id, "template_textarea"))
                                .state(&state_entity)
                                .rows(4)
                                .disabled(self.disabled)
                                .placeholder("Write a prompt with {{variable}} placeholders..."),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_3()
                            .rounded(theme.radius_md())
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background.opacity(0.6))
                            .font_family(theme.font_mono.clone())
                            .children(highlighted_lines),
                    )
            }
            PromptPreviewMode::Rendered => {
                let copy_text = compiled_output.clone();
                let compiled_lines =
                    render_highlighted_text(&compiled_output, &active_pairs, &theme);
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .p_4()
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
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(
                                        div().flex_shrink_0().child(
                                            Icon::new(if missing_count == 0 {
                                                Lucide::CheckCircle2
                                            } else {
                                                Lucide::AlertTriangle
                                            })
                                            .size(px(13.0))
                                            .color(if missing_count == 0 {
                                                theme.status_success()
                                            } else {
                                                theme.status_warning()
                                            }),
                                        ),
                                    )
                                    .child(
                                        div().min_w_0().truncate().child(if missing_count == 0 {
                                            "Compiled prompt ready for dispatch."
                                        } else {
                                            "Unbound {{variables}} remain highlighted in output."
                                        }),
                                    ),
                            )
                            .child(
                                Button::new(slot_id(&self.id, "copy_compiled"), "Copy Prompt")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Outline)
                                    .icon(Lucide::Copy)
                                    .disabled(self.disabled)
                                    .on_click(move |_, _, app| {
                                        app.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ));
                                        toast_info(
                                            "Compiled prompt copied",
                                            Some("Copied rendered prompt text to clipboard."),
                                            app,
                                        );
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_3p5()
                            .rounded(theme.radius_md())
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background.opacity(0.6))
                            .children(compiled_lines),
                    )
            }
        };

        let footer = render_footer(
            &self.id,
            &detected_vars,
            &active_pairs,
            self.selected_variable,
            self.disabled,
            self.on_variable_click,
            outer_r,
            &theme,
        );

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(outer_r)
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .shadow_sm()
            .disabled_style(self.disabled)
            .child(header)
            .child(body)
            .child(footer)
    }
}
