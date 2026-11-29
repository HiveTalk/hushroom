//! Virtualized Code Editor Gutter (`Line Numbers`, `▾`/`▸` CST Folding, `·` Wrap & Block Spacers,
//! and Clickable 3-Way Git Diff Stripes) (`anthos_ui::code_editor::gutter`).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use anthos_core::Theme;
use anthos_primitives::child_id;
use anthos_syntax::SyntaxMap;
use anthos_text::{BufferSnapshot, CodeEditorState, DisplayRowItem, DisplaySnapshot, FoldMap, GutterDiffKind};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, FontWeight, MouseButton, Pixels,
    SharedString, Window,
};

use super::{EditorLineDiagnostic, EDITOR_MONO_FONT};

#[derive(Clone, Copy, Debug)]
pub(super) struct GutterRowSpec {
    pub display_row: u32,
    pub buffer_row: u32,
    pub is_folded: bool,
    pub unfold_end_row: Option<u32>,
    pub is_wrap_cont: bool,
    pub is_custom_block: bool,
}

pub(super) fn collect_foldable_ends(
    smap_opt: Option<&Arc<RwLock<SyntaxMap>>>,
    snap: &BufferSnapshot,
) -> BTreeMap<u32, u32> {
    let mut ends = BTreeMap::new();
    let Some(smap) = smap_opt else { return ends };
    if let Ok(mut guard) = smap.write() {
        if guard.version() != snap.version() {
            guard.reparse(snap);
        }
        for sym in guard.symbols() {
            if sym.end_line > sym.start_line {
                let s = sym.start_line.saturating_sub(1);
                let e = sym.end_line.saturating_sub(1);
                ends.entry(s).and_modify(|cur: &mut u32| *cur = (*cur).max(e)).or_insert(e);
            }
        }
    }
    ends
}

pub(super) fn build_gutter_rows(
    disp_snap: Option<&DisplaySnapshot>,
    fold_map: &FoldMap,
    foldable_ends: &BTreeMap<u32, u32>,
    first: u32,
    end: u32,
    total_lines: u32,
) -> Vec<GutterRowSpec> {
    (first..end)
        .map(|dr| {
            if let Some(ds) = disp_snap {
                match ds.row_item(dr) {
                    Some(DisplayRowItem::CustomBlock(_)) => return GutterRowSpec {
                        display_row: dr, buffer_row: 0, is_folded: false,
                        unfold_end_row: None, is_wrap_cont: false, is_custom_block: true,
                    },
                    Some(DisplayRowItem::BufferLine {
                        buffer_row, wrap_subrow, folded_placeholder, ..
                    }) => {
                        let br = (*buffer_row).min(total_lines - 1);
                        let is_wrap_cont = *wrap_subrow > 0;
                        return GutterRowSpec {
                            display_row: dr,
                            buffer_row: br,
                            is_folded: !is_wrap_cont
                                && (folded_placeholder.is_some() || fold_map.fold_at_header(br).is_some()),
                            unfold_end_row: (!is_wrap_cont).then(|| foldable_ends.get(&br).copied()).flatten(),
                            is_wrap_cont,
                            is_custom_block: false,
                        };
                    }
                    None => {}
                }
            }
            let br = fold_map.to_buffer_row(dr).min(total_lines - 1);
            GutterRowSpec {
                display_row: dr,
                buffer_row: br,
                is_folded: fold_map.fold_at_header(br).is_some(),
                unfold_end_row: foldable_ends.get(&br).copied(),
                is_wrap_cont: false,
                is_custom_block: false,
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_editor_gutter(
    id: &ElementId,
    editor: &Entity<CodeEditorState>,
    theme: &Theme,
    total_lines: u32,
    total_content_rows: u32,
    gutter_first: u32,
    gutter_rows: &[GutterRowSpec],
    active_line: usize,
    font_px: f32,
    line_h: Pixels,
    gutter_diags: &[EditorLineDiagnostic],
    gutter_diff: &[(u32, GutterDiffKind)],
    revert_cb: Option<Arc<dyn Fn(u32, &mut Window, &mut App) + 'static>>,
) -> AnyElement {
    let gutter_w = if total_lines >= 100_000 {
        px(72.0)
    } else if total_lines >= 10_000 {
        px(62.0)
    } else {
        px(54.0)
    };

    let mut gutter = div()
        .w(gutter_w)
        .h(line_h * (total_content_rows as f32))
        .flex_shrink_0()
        .pr_2()
        .border_r_1()
        .border_color(theme.border.opacity(0.6))
        .flex()
        .flex_col()
        .items_end()
        .font_family(EDITOR_MONO_FONT)
        .text_size(px(font_px))
        .line_height(line_h)
        .when(gutter_first > 0, |g| {
            g.child(
                div()
                    .w_full()
                    .h(line_h * (gutter_first as f32))
                    .flex_shrink_0(),
            )
        });

    for &spec in gutter_rows {
        let row = spec.buffer_row;
        let line_no = (row + 1) as usize;
        if spec.is_custom_block {
            gutter = gutter.child(
                div()
                    .id(child_id(id, "ln", spec.display_row as usize))
                    .w_full()
                    .h(line_h)
                    .flex_shrink_0(),
            );
            continue;
        }

        let diff_kind = gutter_diff
            .binary_search_by_key(&row, |(r, _)| *r)
            .ok()
            .map(|idx| gutter_diff[idx].1);
        let diff_bar_color = diff_kind.map(|kind| match kind {
            GutterDiffKind::Added => theme.status_success(),
            GutterDiffKind::Modified => theme.status_warning(),
            GutterDiffKind::DeletedAbove => theme.destructive,
            GutterDiffKind::StagedAdded | GutterDiffKind::StagedModified => theme.chart[1],
        });
        let diff_h = if matches!(diff_kind, Some(GutterDiffKind::DeletedAbove)) {
            px(5.0)
        } else {
            line_h
        };
        let rev_for_row = revert_cb.clone();
        let diff_stripe = div()
            .id(child_id(id, "diff", spec.display_row as usize))
            .w(px(3.0))
            .h(diff_h)
            .rounded(theme.radius_xs())
            .when_some(diff_bar_color, |b, c| {
                b.bg(c).when_some(rev_for_row, |el, cb| {
                    el
                        .on_mouse_down(MouseButton::Left, move |_, w, app| cb(row, w, app))
                })
            });

        if spec.is_wrap_cont {
            gutter = gutter.child(
                div()
                    .id(child_id(id, "ln", spec.display_row as usize))
                    .w_full()
                    .h(line_h)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(diff_stripe)
                    .child(
                        div()
                            .text_color(theme.muted_foreground.opacity(0.35))
                            .child("\u{00B7}"),
                    ),
            );
            continue;
        }

        let is_cur = line_no == active_line;
        let has_err = gutter_diags
            .iter()
            .any(|d| d.line == (line_no as u32) && d.is_error);
        let has_warn = !has_err
            && gutter_diags
                .iter()
                .any(|d| d.line == (line_no as u32) && !d.is_error);
        let ln_fg = if has_err {
            theme.destructive
        } else if has_warn {
            theme.status_warning()
        } else if is_cur {
            theme.foreground
        } else {
            theme.muted_foreground.opacity(0.55)
        };

        let ed_fold = editor.clone();
        let fold_marker = if spec.is_folded {
            Some(
                div()
                    .id(child_id(id, "fold", spec.display_row as usize))
                    .text_color(theme.primary)
                    .on_mouse_down(MouseButton::Left, move |_, _, app| {
                        ed_fold.update(app, |s, cx| {
                            s.display_map.fold_map.unfold(row);
                            cx.notify();
                        });
                    })
                    .child("\u{25B8}"),
            )
        } else {
            spec.unfold_end_row.map(|end_row| {
                div()
                    .id(child_id(id, "fold", spec.display_row as usize))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .on_mouse_down(MouseButton::Left, move |_, _, app| {
                        ed_fold.update(app, |s, cx| {
                            s.display_map.fold_map.toggle_fold(row, end_row);
                            cx.notify();
                        });
                    })
                    .child("\u{25BE}")
            })
        };

        gutter = gutter.child(
            div()
                .id(child_id(id, "ln", spec.display_row as usize))
                .w_full()
                .h(line_h)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_between()
                .child(diff_stripe)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when_some(fold_marker, |d, m| d.child(m))
                        .child(
                            div()
                                .text_color(ln_fg)
                                .when(is_cur || has_err || has_warn, |d| {
                                    d.font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(SharedString::from(line_no.to_string())),
                        ),
                ),
        );
    }

    gutter.into_any_element()
}
