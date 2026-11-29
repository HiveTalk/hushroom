use std::sync::Arc;

use anthos_core::Theme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_syntax::SyntaxLang;
use anthos_text::{CodeBuffer, CodeEditorState, LineEnding};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, FontWeight, SharedString, Window,
};

use super::{ProposedCodeHunk, EDITOR_MONO_FONT};
use crate::badge::{Badge, BadgeVariant};
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::code_block::CodeBlock;

pub(super) struct EditorHeaderParams<'a> {
    pub id: &'a ElementId,
    pub theme: &'a Theme,
    pub editor: &'a Entity<CodeEditorState>,
    pub title: SharedString,
    pub lang: SyntaxLang,
    pub line_ending: LineEnding,
    pub is_dirty: bool,
    pub is_soft_wrapped: bool,
    pub active_line: usize,
    pub active_col: usize,
    pub cursor_count: usize,
    pub inlay_count: usize,
    pub vim_badge: Option<&'static str>,
    pub buf_ent: Entity<CodeBuffer>,
    pub save_cb: Option<Arc<dyn Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static>>,
}

pub(super) fn render_editor_header(p: EditorHeaderParams<'_>) -> AnyElement {
    let eol_label = match p.line_ending {
        LineEnding::Windows => "CRLF",
        LineEnding::Unix => "LF",
    };

    div()
        .h(px(34.0))
        .w_full()
        .min_w_0()
        .rounded_t(anthos_core::inner_radius(p.theme.radius_lg()))
        .overflow_hidden()
        .flex_shrink_0()
        .px_3()
        .border_b_1()
        .border_color(p.theme.border.opacity(0.75))
        .bg(p.theme.muted.opacity(0.3))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap()
                        .font_family(EDITOR_MONO_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.theme.foreground)
                        .child(p.title),
                )
                .when(p.is_dirty, |d| {
                    d.child(Badge::new("modified").variant(BadgeVariant::Secondary))
                })
                .when(p.cursor_count > 1, |d| {
                    d.child(
                        Badge::new(format!("{} carets", p.cursor_count))
                            .variant(BadgeVariant::Default),
                    )
                })
                .when(p.inlay_count > 0, |d| {
                    d.child(
                        Badge::new(format!("{} inlays", p.inlay_count))
                            .variant(BadgeVariant::Outline),
                    )
                })
                .when_some(p.vim_badge, |d, lbl| {
                    d.child(Badge::new(lbl).variant(BadgeVariant::Default))
                })
                .child(Badge::new(p.lang.label()).variant(BadgeVariant::Outline))
                .child(Badge::new(eol_label).variant(BadgeVariant::Outline)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_family(EDITOR_MONO_FONT)
                        .text_color(p.theme.muted_foreground)
                        .child(SharedString::from(format!(
                            "Ln {}, Col {}",
                            p.active_line, p.active_col
                        ))),
                )
                .child({
                    let ed_wrap = p.editor.clone();
                    Button::new(
                        slot_id(p.id, "wrap_btn"),
                        if p.is_soft_wrapped { "Wrap: On" } else { "Wrap" },
                    )
                    .size(ButtonSize::Xs)
                    .variant(if p.is_soft_wrapped {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .on_click(move |_, _, app| {
                        ed_wrap.update(app, |s, cx| {
                            s.toggle_soft_wrap(88, cx);
                        });
                    })
                })
                .when_some(p.save_cb, |d, cb| {
                    let buf_for_save = p.buf_ent.clone();
                    d.child(
                        Button::new(slot_id(p.id, "save_btn"), "Save")
                            .size(ButtonSize::Xs)
                            .variant(if p.is_dirty {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Ghost
                            })
                            .on_click(move |_, w, a| cb(&buf_for_save, w, a)),
                    )
                }),
        )
        .into_any_element()
}

pub(super) fn render_hunk_banner(
    id: &ElementId,
    theme: &Theme,
    hunk: ProposedCodeHunk,
    accept_cb: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    reject_cb: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .p_3()
        .border_b_1()
        .border_color(theme.ring.opacity(0.5))
        .bg(theme.accent.opacity(0.28))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            Icon::new(Lucide::Sparkles)
                                .size(px(13.0))
                                .color(theme.chart[1]),
                        )
                        .child(hunk.summary),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(reject_cb, |d, cb| {
                            d.child(
                                Button::new(slot_id(id, "reject_hunk"), "Reject")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Outline)
                                    .on_click(move |_, w, a| cb(w, a)),
                            )
                        })
                        .when_some(accept_cb, |d, cb| {
                            d.child(
                                Button::new(slot_id(id, "accept_hunk"), "Accept Hunk")
                                    .size(ButtonSize::Xs)
                                    .icon(Lucide::Check)
                                    .on_click(move |_, w, a| cb(w, a)),
                            )
                        }),
                ),
        )
        .child(
            CodeBlock::new(slot_id(id, "hunk_diff"), hunk.diff_preview)
                .unified_diff(true)
                .compact(true),
        )
        .into_any_element()
}
