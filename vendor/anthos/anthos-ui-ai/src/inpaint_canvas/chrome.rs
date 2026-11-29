use std::sync::Arc;

use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_ui::{Badge, Button, ButtonSize, ButtonVariant};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, FontWeight, IntoElement, SharedString,
    Window,
};

use super::model::{InpaintMaskState, InpaintTool};

pub(super) type ApplyInpaintCallback = Arc<dyn Fn(f32, &mut Window, &mut App) + 'static>;

pub(super) fn render_inpaint_toolbar(
    id: &ElementId,
    snap: &InpaintMaskState,
    coverage: f32,
    st_ent: &Entity<InpaintMaskState>,
    theme: &Theme,
) -> AnyElement {
    let outer_r = theme.radius_xl();
    let (st_brush, st_erase, st_sm, st_md, st_lg, st_vis, st_undo, st_clear) = (
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
        st_ent.clone(),
    );

    div()
        .w_full()
        .min_w_0()
        .rounded_t_inner(outer_r)
        .px_3()
        .py_2()
        .bg(theme.card)
        .border_b_1()
        .border_color(theme.border)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new(slot_id(id, "tool_brush"), "Brush")
                        .size(ButtonSize::Xs)
                        .variant(if snap.tool == InpaintTool::Brush {
                            ButtonVariant::Default
                        } else {
                            ButtonVariant::Outline
                        })
                        .icon(Lucide::Brush)
                        .on_click(move |_, _, cx| {
                            st_brush.update(cx, |s, cx| {
                                s.tool = InpaintTool::Brush;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "tool_erase"), "Eraser")
                        .size(ButtonSize::Xs)
                        .variant(if snap.tool == InpaintTool::Eraser {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Outline
                        })
                        .icon(Lucide::Eraser)
                        .on_click(move |_, _, cx| {
                            st_erase.update(cx, |s, cx| {
                                s.tool = InpaintTool::Eraser;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "sz_sm"), "Sm")
                        .size(ButtonSize::Xs)
                        .variant(if snap.brush_radius_norm < 0.04 {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(move |_, _, cx| {
                            st_sm.update(cx, |s, cx| {
                                s.brush_radius_norm = 0.03;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "sz_md"), "Md")
                        .size(ButtonSize::Xs)
                        .variant(
                            if (0.04..=0.075).contains(&snap.brush_radius_norm) {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            },
                        )
                        .on_click(move |_, _, cx| {
                            st_md.update(cx, |s, cx| {
                                s.brush_radius_norm = 0.055;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "sz_lg"), "Lg")
                        .size(ButtonSize::Xs)
                        .variant(if snap.brush_radius_norm > 0.075 {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_click(move |_, _, cx| {
                            st_lg.update(cx, |s, cx| {
                                s.brush_radius_norm = 0.095;
                                cx.notify();
                            });
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(Badge::mono(format!("Mask {coverage:.0}%")))
                .child(
                    Button::new(slot_id(id, "vis_btn"), "")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(if snap.show_mask {
                            Lucide::Eye
                        } else {
                            Lucide::EyeOff
                        })
                        .on_click(move |_, _, cx| {
                            st_vis.update(cx, |s, cx| {
                                s.show_mask = !s.show_mask;
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "undo_btn"), "Undo")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Undo2)
                        .disabled(snap.strokes.is_empty())
                        .on_click(move |_, _, cx| {
                            st_undo.update(cx, |s, cx| {
                                s.undo();
                                cx.notify();
                            });
                        }),
                )
                .child(
                    Button::new(slot_id(id, "clear_btn"), "Clear")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Trash)
                        .disabled(snap.strokes.is_empty())
                        .on_click(move |_, _, cx| {
                            st_clear.update(cx, |s, cx| {
                                s.clear();
                                cx.notify();
                            });
                        }),
                ),
        )
        .into_any_element()
}

pub(super) fn render_inpaint_footer(
    id: &ElementId,
    prompt_text: SharedString,
    run_label: SharedString,
    coverage: f32,
    apply_cb: Option<ApplyInpaintCallback>,
    theme: &Theme,
) -> AnyElement {
    let outer_r = theme.radius_xl();

    div()
        .w_full()
        .min_w_0()
        .rounded_b_inner(outer_r)
        .px_3()
        .py_2p5()
        .bg(theme.card)
        .border_t_1()
        .border_color(theme.border)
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
                    Icon::new(Lucide::WandSparkles)
                        .size(px(14.0))
                        .color(theme.primary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(prompt_text),
                ),
        )
        .child(
            Button::new(slot_id(id, "apply_inpaint"), run_label)
                .size(ButtonSize::Sm)
                .icon(Lucide::Sparkles)
                .disabled(coverage <= 0.1)
                .on_click(move |_, win, app| {
                    if let Some(ref cb) = apply_cb {
                        cb(coverage, win, app);
                    }
                }),
        )
        .into_any_element()
}
