use anthos_core::Theme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use anthos_syntax::SyntaxLang;
use gpui::{div, prelude::*, px, AnyElement, ElementId, FontWeight, Hsla, IntoElement, SharedString};

use crate::code_block::CodeBlock;

use super::inline::styled_inline_markdown;
use super::parser::MarkdownListKind;

pub(super) fn render_heading_block(
    level: u8,
    text: &str,
    compact: bool,
    theme: &Theme,
) -> AnyElement {
    let inline = styled_inline_markdown(text, theme, false);
    match (compact, level) {
        (true, 1 | 2) => div()
            .w_full()
            .min_w_0()
            .pt_1()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .child(inline)
            .into_any_element(),
        (true, _) => div()
            .w_full()
            .min_w_0()
            .pt_0p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .child(inline)
            .into_any_element(),
        (false, 1) => div()
            .w_full()
            .min_w_0()
            .pt_1p5()
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .text_color(theme.foreground)
            .child(inline)
            .into_any_element(),
        (false, 2) => div()
            .w_full()
            .min_w_0()
            .pt_1p5()
            .pb_0p5()
            .border_b_1()
            .border_color(theme.border.opacity(0.6))
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .child(inline)
            .into_any_element(),
        (false, _) => div()
            .w_full()
            .min_w_0()
            .pt_1()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .child(inline)
            .into_any_element(),
    }
}

pub(super) fn render_callout_block(kind: String, body: &str, theme: &Theme) -> AnyElement {
    let (accent, bg_tone, icon) = match kind.as_str() {
        "IMPORTANT" => (theme.primary, theme.primary.opacity(0.08), Lucide::Sparkles),
        "TIP" => (
            theme.status_success(),
            theme.status_success_surface(),
            Lucide::CheckCircle2,
        ),
        "WARNING" => (
            theme.status_warning(),
            theme.status_warning_surface(),
            Lucide::AlertTriangle,
        ),
        "CAUTION" => (
            theme.destructive,
            theme.destructive.opacity(0.08),
            Lucide::Shield,
        ),
        _ => (theme.ring, theme.surface_sunken(), Lucide::Info),
    };
    div()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .rounded(theme.radius_md())
        .bg(bg_tone)
        .flex()
        .items_stretch()
        .gap_3()
        .child(
            div()
                .w(px(3.0))
                .flex_shrink_0()
                .rounded(theme.radius_full())
                .bg(accent),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(icon).size(px(12.0)).color(accent))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child(kind),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .line_height(px(18.0))
                        .text_color(theme.foreground)
                        .child(styled_inline_markdown(body, theme, false)),
                ),
        )
        .into_any_element()
}

pub(super) fn render_code_block(
    id: &ElementId,
    code_idx: &mut usize,
    lang: &str,
    source: &str,
) -> AnyElement {
    let trimmed_buf = source.trim_end_matches(['\r', '\n']);
    let tag = lang.trim();
    let is_diff = tag.eq_ignore_ascii_case("diff") || tag.ends_with(":diff");
    let syn = if is_diff {
        SyntaxLang::Rust
    } else if let Some(mapped) = SyntaxLang::from_fence_tag(tag) {
        mapped
    } else {
        SyntaxLang::detect(trimmed_buf)
    };
    let title = if !tag.is_empty() {
        SharedString::from(tag.to_string())
    } else {
        SharedString::from(syn.label())
    };
    let cid = child_id(id, "md_code", *code_idx);
    *code_idx += 1;
    CodeBlock::new(cid, trimmed_buf.to_string())
        .lang(syn)
        .filename(title)
        .unified_diff(is_diff)
        .compact(true)
        .into_any_element()
}

pub(super) fn render_table_block(
    headers: &[String],
    rows: &[Vec<String>],
    theme: &Theme,
) -> AnyElement {
    let mut hdr = div()
        .w_full()
        .min_w_0()
        .px_3()
        .py_1p5()
        .bg(theme.surface_sunken())
        .border_b_1()
        .border_color(theme.border)
        .flex()
        .items_center()
        .gap_3();
    for h in headers {
        hdr = hdr.child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(styled_inline_markdown(h, theme, false)),
        );
    }
    let mut tbl = div()
        .w_full()
        .min_w_0()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(hdr);
    for (ri, r) in rows.iter().enumerate() {
        let mut r_div = div()
            .w_full()
            .min_w_0()
            .px_3()
            .py_1p5()
            .when(ri + 1 < rows.len(), |d| {
                d.border_b_1().border_color(theme.border.opacity(0.5))
            })
            .flex()
            .items_start()
            .gap_3();
        for cell in r {
            r_div = r_div.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .line_height(px(17.0))
                    .text_color(theme.foreground)
                    .child(styled_inline_markdown(cell, theme, false)),
            );
        }
        tbl = tbl.child(r_div);
    }
    tbl.into_any_element()
}

pub(super) fn render_list_block(
    items: Vec<(MarkdownListKind, String)>,
    compact: bool,
    muted: bool,
    base_fg: Hsla,
    theme: &Theme,
) -> AnyElement {
    let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();
    for (kind, item_text) in items {
        let marker: AnyElement = match kind {
            MarkdownListKind::Bullet => div()
                .mt(if compact { px(6.5) } else { px(8.0) })
                .size(px(4.5))
                .flex_shrink_0()
                .rounded(theme.radius_full())
                .bg(if muted {
                    theme.muted_foreground.opacity(0.75)
                } else {
                    theme.primary.opacity(0.85)
                })
                .into_any_element(),
            MarkdownListKind::Numbered(n) => div()
                .min_w(px(16.0))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(format!("{n}."))
                .into_any_element(),
            MarkdownListKind::Task(done) => div()
                .mt(px(2.5))
                .flex_shrink_0()
                .child(
                    Icon::new(if done {
                        Lucide::CheckSquare
                    } else {
                        Lucide::Square
                    })
                    .size(px(12.5))
                    .color(if done {
                        theme.status_success()
                    } else {
                        theme.muted_foreground
                    }),
                )
                .into_any_element(),
        };
        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .text_color(base_fg)
            .child(styled_inline_markdown(&item_text, theme, muted));
        text_col = if compact {
            text_col.text_xs().line_height(px(18.0))
        } else {
            text_col.text_sm().line_height(px(21.0))
        };
        list = list.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2()
                .child(marker)
                .child(text_col),
        );
    }
    list.into_any_element()
}
