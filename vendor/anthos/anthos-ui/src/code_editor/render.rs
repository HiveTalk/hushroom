use std::sync::Arc;

use anthos_core::{refine_style, ActiveAppSettings, ActiveTheme, StyledExt as _};
use anthos_primitives::slot_id;
use anthos_scroll::{SmoothScrollState, SmoothScrollViewport};
use anthos_text::Point;
use gpui::{div, prelude::*, px, App, IntoElement, RenderOnce, SharedString, Window};

use super::chrome::{render_editor_header, render_hunk_banner, EditorHeaderParams};
use super::gutter::{build_gutter_rows, collect_foldable_ends, render_editor_gutter};
use super::highlight::{make_slice_highlighter, make_syntax_highlighter};
use super::{CodeEditor, EDITOR_MONO_FONT, GUTTER_OVERSCAN_ROWS, MIN_EDITOR_ROWS};

impl RenderOnce for CodeEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let app_cfg = cx.app_settings().clone();
        let font_px = app_cfg.editor_font_size.clamp(10.5, 18.5);
        let line_h = px((font_px * 1.58).round().max(18.0));
        let lh_f = f32::from(line_h).max(1.0);
        let show_gutter = app_cfg.editor_line_numbers;
        let lang = self.lang;
        let disabled = self.disabled;
        let on_change = (!disabled).then_some(self.on_change).flatten();
        let on_save = (!disabled).then_some(self.on_save).flatten();
        let smap_opt = self.syntax_map;
        let smap_for_obj = smap_opt.clone();
        let smap_for_gutter = smap_opt.clone();
        let diags_arc = Arc::new(self.diagnostics);
        let diag_rev = self.diagnostic_revision;
        let gutter_diags = diags_arc.clone();

        let pending_reveal = self.state.update(cx, |s, _| {
            s.min_rows = MIN_EDITOR_ROWS;
            if smap_opt.is_some() || !diags_arc.is_empty() {
                s.slice_highlighter = Some(make_slice_highlighter(smap_opt, lang, diags_arc));
                s.diagnostic_revision = diag_rev;
            } else {
                s.slice_highlighter = None;
                s.diagnostic_revision = 0;
                s.highlighter = Some(make_syntax_highlighter(lang));
            }
            s.text_object_resolver = smap_for_obj.map(|smap| -> anthos_text::TextObjectResolver {
                Arc::new(move |snap, offset, obj| {
                    let kind = match obj {
                        anthos_text::VimTextObject::AroundFunction => {
                            anthos_syntax::TextObjectKind::AroundFunction
                        }
                        anthos_text::VimTextObject::InsideFunction => {
                            anthos_syntax::TextObjectKind::InsideFunction
                        }
                        anthos_text::VimTextObject::AroundClass => {
                            anthos_syntax::TextObjectKind::AroundClass
                        }
                        anthos_text::VimTextObject::InsideClass => {
                            anthos_syntax::TextObjectKind::InsideClass
                        }
                        anthos_text::VimTextObject::AroundCall => {
                            anthos_syntax::TextObjectKind::AroundCall
                        }
                        anthos_text::VimTextObject::InsideCall => {
                            anthos_syntax::TextObjectKind::InsideCall
                        }
                        anthos_text::VimTextObject::AroundBlock => {
                            anthos_syntax::TextObjectKind::AroundBlock
                        }
                        anthos_text::VimTextObject::InsideBlock => {
                            anthos_syntax::TextObjectKind::InsideBlock
                        }
                        anthos_text::VimTextObject::InnerWord
                        | anthos_text::VimTextObject::AroundWord => {
                            return None;
                        }
                    };
                    let mut guard = smap.write().ok()?;
                    if guard.version() != snap.version() {
                        guard.reparse(snap);
                    }
                    anthos_syntax::select_text_object(guard.cst(), offset, kind)
                })
            });
            if on_change.is_some() {
                s.on_change = on_change;
            }
            if on_save.is_some() {
                s.on_save = on_save.clone();
            }
            s.take_pending_reveal_row()
        });

        let (
            buf_ent,
            buf_snap,
            total_lines,
            active_line,
            active_col,
            cursor_count,
            inlay_count,
            vim_badge,
            is_dirty,
            line_ending,
            display_map,
            is_soft_wrapped,
        ) = {
            let s = self.state.read(cx);
            let buf_ent = s.buffer().clone();
            let (ln, col) = s.cursor_line_col(cx);
            let cc = s.cursor_count();
            let ic = s
                .display_map
                .inlay_map
                .inlays_for_row((ln.saturating_sub(1)) as u32)
                .len();
            let vb = s.vim_enabled.then(|| s.vim_state.mode.badge_label());
            let b = buf_ent.read(cx);
            let count = b.line_count().max(1);
            let dirty = self.dirty_override.unwrap_or_else(|| b.is_dirty());
            let wrapped = s.display_map.wrap_map.wrap_width_cols.is_some();
            (
                buf_ent.clone(),
                b.snapshot(),
                count,
                ln,
                col,
                cc,
                ic,
                vb,
                dirty,
                b.line_ending(),
                s.display_map.clone(),
                wrapped,
            )
        };
        let fold_map = &display_map.fold_map;
        let has_wrap_or_blocks = is_soft_wrapped || !display_map.blocks().is_empty();
        let disp_snap = has_wrap_or_blocks.then(|| display_map.snapshot(&buf_snap));
        let foldable_ends = collect_foldable_ends(smap_for_gutter.as_ref(), &buf_snap);

        let scroll_state = self.scroll_state.unwrap_or_else(|| {
            window.use_keyed_state(slot_id(&self.id, "editor_scroll"), cx, |_, _| {
                SmoothScrollState::new()
            })
        });

        if let Some(reveal_row) = pending_reveal {
            let reveal_disp_row = if has_wrap_or_blocks {
                display_map
                    .buffer_point_to_display_point(Point::new(reveal_row, 0), &buf_snap)
                    .row
            } else {
                fold_map.to_fold_row(reveal_row)
            };
            let row_top = 12.0 + lh_f * (reveal_disp_row as f32);
            let row_bot = row_top + lh_f + 12.0;
            let (cur_y, vp_h) = {
                let ss = scroll_state.read(cx);
                (ss.scroll_y(), ss.viewport_height())
            };
            if row_top < cur_y {
                scroll_state.update(cx, |ss, _| ss.set_scroll_y_synced((row_top - 12.0).max(0.0)));
            } else if row_bot > cur_y + vp_h {
                scroll_state.update(cx, |ss, _| {
                    ss.set_scroll_y_synced((row_bot - vp_h + 12.0).max(0.0));
                });
            }
        }

        let (scroll_y, vp_h) = {
            let ss = scroll_state.read(cx);
            let measured = ss.viewport_height();
            let win_h = f32::from(window.viewport_size().height).max(300.0);
            (ss.scroll_y().max(0.0), measured.max(win_h))
        };
        let total_display_rows = disp_snap
            .as_ref()
            .map(|ds| ds.display_row_count().max(1))
            .unwrap_or_else(|| {
                total_lines
                    .saturating_sub(fold_map.hidden_row_count())
                    .max(1)
            });
        let raw_first = (scroll_y / lh_f).floor() as u32;
        let gutter_first = raw_first
            .saturating_sub(GUTTER_OVERSCAN_ROWS)
            .min(total_display_rows.saturating_sub(1));
        let raw_end = ((scroll_y + vp_h) / lh_f).ceil() as u32;
        let gutter_end = (raw_end + GUTTER_OVERSCAN_ROWS)
            .min(total_display_rows)
            .max(gutter_first + 1);
        let total_content_rows = total_display_rows.max(MIN_EDITOR_ROWS);
        let gutter_rows = build_gutter_rows(
            disp_snap.as_ref(),
            fold_map,
            &foldable_ends,
            gutter_first,
            gutter_end,
            total_lines,
        );

        let gutter = render_editor_gutter(
            &self.id,
            &self.state,
            &theme,
            total_lines,
            total_content_rows,
            gutter_first,
            &gutter_rows,
            active_line,
            font_px,
            line_h,
            &gutter_diags,
            &self.gutter_diff,
            (!disabled).then_some(self.on_revert_gutter_row).flatten(),
        );

        let accept_cb = (!disabled).then_some(self.on_accept_hunk).flatten();
        let reject_cb = (!disabled).then_some(self.on_reject_hunk).flatten();
        let hunk_banner = self
            .proposed_hunk
            .map(|hunk| render_hunk_banner(&self.id, &theme, hunk, accept_cb, reject_cb));

        let title = self
            .filename
            .unwrap_or_else(|| SharedString::from(lang.label()));
        let header = render_editor_header(EditorHeaderParams {
            id: &self.id,
            theme: &theme,
            editor: &self.state,
            title,
            lang,
            line_ending,
            is_dirty,
            is_soft_wrapped,
            active_line,
            active_col,
            cursor_count,
            inlay_count,
            vim_badge,
            buf_ent,
            save_cb: on_save,
        });

        let root = div()
            .id(self.id.clone())
            .size_full()
            .min_w_0()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .overflow_hidden()
            .flex()
            .flex_col()
            .disabled_style(disabled)
            .child(header)
            .when_some(hunk_banner, |d, b| d.child(b))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        SmoothScrollViewport::new(slot_id(&self.id, "viewport"), &scroll_state)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .py_3()
                                    .px_2()
                                    .flex()
                                    .items_start()
                                    .gap_3()
                                    .when(show_gutter, |d| d.child(gutter))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(EDITOR_MONO_FONT)
                                            .text_size(px(font_px))
                                            .line_height(line_h)
                                            .child(self.state),
                                    ),
                            ),
                    ),
            );

        refine_style(root, &self.style)
    }
}
