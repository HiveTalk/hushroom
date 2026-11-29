use std::time::Duration;

use anthos_core::{refine_style, ActiveTheme, ControlSize, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id};
use anthos_syntax::{highlight_ranges, SyntaxLang};
use gpui::{
    div, prelude::*, px, App, ClipboardItem, FontWeight, IntoElement, RenderOnce, SharedString,
    StyledText, Window,
};

use super::{CodeBlock, CodeLineDiff};
use crate::button::{Button, ButtonSize, ButtonVariant};

struct CopyBadgeState {
    copied: bool,
    generation: u64,
}

impl RenderOnce for CodeBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let copied_state =
            window.use_keyed_state(slot_id(&self.id, "copied"), cx, |_, _| CopyBadgeState {
                copied: false,
                generation: 0,
            });
        let is_copied = copied_state.read(cx).copied;

        let raw = self.source.as_ref();
        let mut clean_lines: Vec<(CodeLineDiff, String)> = Vec::new();
        let mut added_count = 0usize;
        let mut removed_count = 0usize;

        for raw_line in raw.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if self.parse_unified_diff {
                if let Some(rest) = line.strip_prefix("+ ") {
                    added_count += 1;
                    clean_lines.push((CodeLineDiff::Added, rest.to_string()));
                    continue;
                } else if line == "+" {
                    added_count += 1;
                    clean_lines.push((CodeLineDiff::Added, String::new()));
                    continue;
                } else if let Some(rest) = line.strip_prefix("- ") {
                    removed_count += 1;
                    clean_lines.push((CodeLineDiff::Removed, rest.to_string()));
                    continue;
                } else if line == "-" {
                    removed_count += 1;
                    clean_lines.push((CodeLineDiff::Removed, String::new()));
                    continue;
                } else if let Some(rest) = line.strip_prefix("  ") {
                    clean_lines.push((CodeLineDiff::Context, rest.to_string()));
                    continue;
                }
            }
            clean_lines.push((CodeLineDiff::Context, line.to_string()));
        }

        let joined_clean: String = clean_lines
            .iter()
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let resolved_lang = self
            .lang
            .unwrap_or_else(|| SyntaxLang::detect(&joined_clean));
        let full_spans = highlight_ranges(&joined_clean, resolved_lang, &theme.syntax);

        let is_compact = self.compact || matches!(self.size, ControlSize::Xs | ControlSize::Sm);
        let row_h = if is_compact { px(18.0) } else { px(19.0) };

        let mut rows = Vec::with_capacity(clean_lines.len());
        let mut byte_offset = 0usize;
        for (idx, &(mut diff_kind, ref text)) in clean_lines.iter().enumerate() {
            let line_no = idx + 1;
            if diff_kind == CodeLineDiff::Context && self.highlighted_lines.contains(&line_no) {
                diff_kind = CodeLineDiff::Highlighted;
            }
            let line_start = byte_offset;
            let line_end = line_start + text.len();
            byte_offset = line_end + 1;

            let mut local_spans = Vec::new();
            for (range, style) in &full_spans {
                if range.end <= line_start {
                    continue;
                }
                if range.start >= line_end {
                    break;
                }
                let s = range.start.max(line_start) - line_start;
                let e = range.end.min(line_end) - line_start;
                if s < e {
                    local_spans.push((s..e, *style));
                }
            }

            let code_el = if text.is_empty() {
                div().min_h(row_h).into_any_element()
            } else {
                let shared = SharedString::from(text.clone());
                let styled = if local_spans.is_empty() {
                    StyledText::new(shared)
                } else {
                    StyledText::new(shared).with_highlights(local_spans)
                };
                div()
                    .min_h(row_h)
                    .whitespace_nowrap()
                    .child(styled)
                    .into_any_element()
            };

            let (row_bg, marker_ch, marker_color) = match diff_kind {
                CodeLineDiff::Added => (
                    Some(theme.chart[1].opacity(0.16)),
                    "+",
                    theme.chart[1],
                ),
                CodeLineDiff::Removed => (
                    Some(theme.destructive.opacity(0.15)),
                    "-",
                    theme.destructive,
                ),
                CodeLineDiff::Highlighted => (
                    Some(theme.accent.opacity(0.65)),
                    " ",
                    theme.muted_foreground,
                ),
                CodeLineDiff::Context => (None, " ", theme.muted_foreground.opacity(0.65)),
            };

            let mut line_row = div()
                .id(child_id(&self.id, "cb_line", idx))
                .w_full()
                .min_w_0()
                .px_3()
                .flex()
                .items_center()
                .gap_2p5()
                .when_some(row_bg, |d, bg| d.bg(bg));

            if self.show_line_numbers {
                line_row = line_row.child(
                    div()
                        .w(px(24.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground.opacity(0.6))
                        .child(SharedString::from(format!("{line_no:>2}"))),
                );
            }
            if self.parse_unified_diff {
                line_row = line_row.child(
                    div()
                        .w(px(10.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::BOLD)
                        .text_color(marker_color)
                        .child(marker_ch),
                );
            }
            line_row = line_row.child(div().flex_1().min_w_0().overflow_x_hidden().child(code_el));
            rows.push(line_row.into_any_element());
        }

        let copy_payload = SharedString::from(joined_clean);
        let copied_click = copied_state.clone();
        let copy_btn_id = slot_id(&self.id, "copy_btn");

        let title_label = self
            .filename
            .unwrap_or_else(|| SharedString::from(resolved_lang.label()));

        let diff_summary = (added_count > 0 || removed_count > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_family(theme.font_mono.clone())
                .when(added_count > 0, |d| {
                    d.child(
                        div()
                            .text_color(theme.chart[1])
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(format!("+{added_count}"))),
                    )
                })
                .when(removed_count > 0, |d| {
                    d.child(
                        div()
                            .text_color(theme.destructive)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(format!("-{removed_count}"))),
                    )
                })
        });

        let header = div()
            .w_full()
            .rounded_t_inner(theme.radius_lg())
            .px_3p5()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border.opacity(0.75))
            .bg(theme.muted.opacity(0.30))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        Icon::new(if resolved_lang == SyntaxLang::Shell {
                            Lucide::Terminal
                        } else {
                            Lucide::File
                        })
                        .size(px(13.0))
                        .color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.font_mono.clone())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground.opacity(0.9))
                            .child(title_label),
                    )
                    .children(diff_summary),
            )
            .child(
                Button::new(copy_btn_id, if is_copied { "Copied" } else { "Copy" })
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .icon(if is_copied { Lucide::Check } else { Lucide::Copy })
                    .on_click(move |_, win, app| {
                        app.write_to_clipboard(ClipboardItem::new_string(copy_payload.to_string()));
                        let copy_gen = copied_click.update(app, |st, app| {
                            st.copied = true;
                            st.generation = st.generation.wrapping_add(1);
                            app.notify();
                            st.generation
                        });
                        let copied_reset = copied_click.clone();
                        win.spawn(app, async move |cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(1800))
                                .await;
                            let _ = cx.update(|_, app| {
                                copied_reset.update(app, |st, app| {
                                    if st.generation == copy_gen {
                                        st.copied = false;
                                        app.notify();
                                    }
                                });
                            });
                        })
                        .detach();
                    }),
            );

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(theme.border)
            .bg(if theme.is_dark {
                theme.card
            } else {
                theme.muted.opacity(0.35)
            })
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .when(is_compact, |d| d.py_2().text_xs())
                    .when(!is_compact && matches!(self.size, ControlSize::Lg), |d| {
                        d.py_3().text_sm()
                    })
                    .when(!is_compact && !matches!(self.size, ControlSize::Lg), |d| {
                        d.py_2p5().text_xs()
                    })
                    .font_family(theme.font_mono.clone())
                    .line_height(row_h)
                    .text_color(theme.foreground)
                    .flex()
                    .flex_col()
                    .children(rows),
            );

        refine_style(root, &self.style)
    }
}
