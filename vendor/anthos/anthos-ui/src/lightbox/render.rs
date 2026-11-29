use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::Lucide;
use anthos_primitives::{child_id, slot_id, Controllable, ModalLayout, ModalPortal};
use gpui::{div, prelude::*, px, App, FontWeight, IntoElement, RenderOnce, SharedString, Window};

use crate::badge::{Badge, BadgeVariant};
use crate::button::{Button, ButtonSize, ButtonVariant};

use super::{
    clamp_zoom_percent, Lightbox, LightboxSlide, MAX_ZOOM_PERCENT, MIN_ZOOM_PERCENT,
    ZOOM_STEP_PERCENT,
};

impl RenderOnce for Lightbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let idx_state = Controllable::new(
            slot_id(&self.id, "index"),
            self.active_index,
            self.default_index,
            window,
            cx,
        );
        let zoom_state = Controllable::new(
            slot_id(&self.id, "zoom"),
            self.zoom_percent,
            self.default_zoom_percent,
            window,
            cx,
        );

        let is_open = open_state.get();
        let emit_open = open_state.emitter(self.on_open_change);
        let emit_nav = idx_state.emitter(self.on_navigate);
        let emit_zoom = zoom_state.emitter(self.on_zoom_change);

        let total = self.slides.len();
        let safe_idx = if total == 0 {
            0
        } else {
            idx_state.get().min(total - 1)
        };
        let zoom = clamp_zoom_percent(zoom_state.get());
        let current_slide = self
            .slides
            .get(safe_idx)
            .cloned()
            .unwrap_or_else(|| LightboxSlide::new("Empty Lightbox"));

        let lb_id = self.id.clone();
        let close_fn = emit_open.clone();
        let content_style = self.style;

        ModalPortal::new(self.id)
            .open(is_open)
            .layout(ModalLayout::Centered)
            .priority(92)
            .on_open_change_arc(Some(emit_open))
            .content(move |_win, _app| {
                let z_out = emit_zoom.clone();
                let z_reset = emit_zoom.clone();
                let z_in = emit_zoom.clone();
                let nav_prev = emit_nav.clone();
                let nav_next = emit_nav.clone();
                let close_x = close_fn;

                let prev_idx = if total <= 1 {
                    0
                } else if safe_idx == 0 {
                    total - 1
                } else {
                    safe_idx - 1
                };
                let next_idx = if total <= 1 { 0 } else { (safe_idx + 1) % total };

                let dots = (0..total).map(|i| {
                    let nav_dot = emit_nav.clone();
                    let active = i == safe_idx;
                    div()
                        .id(child_id(&lb_id, "dot", i))
                        .h(px(6.0))
                        .w(if active { px(18.0) } else { px(6.0) })
                        .rounded(theme.radius_full())
                        .bg(if active { theme.primary } else { theme.border })
                        .on_click(move |_ev, w, app| nav_dot(i, w, app))
                });

                let panel = div()
                    .w(px(760.0))
                    .max_w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .rounded(theme.radius_xl())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .elevation_lg()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .rounded_t_inner(theme.radius_xl())
                            .px_4()
                            .py_2p5()
                            .border_b_1()
                            .border_color(theme.border)
                            .bg(theme.card)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2p5()
                                    .child(Badge::mono(SharedString::from(format!(
                                        "{} / {}",
                                        if total == 0 { 0 } else { safe_idx + 1 },
                                        total
                                    ))))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(current_slide.title.clone()),
                                    )
                                    .children(current_slide.dimensions_label.clone().map(|dim| {
                                        Badge::new(dim).variant(BadgeVariant::Outline)
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Button::new(slot_id(&lb_id, "zoom_out"), "")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Outline)
                                            .icon(Lucide::ZoomOut)
                                            .disabled(zoom <= MIN_ZOOM_PERCENT)
                                            .on_click(move |_ev, w, app| {
                                                z_out(
                                                    clamp_zoom_percent(
                                                        zoom.saturating_sub(ZOOM_STEP_PERCENT),
                                                    ),
                                                    w,
                                                    app,
                                                );
                                            }),
                                    )
                                    .child(
                                        Button::new(
                                            slot_id(&lb_id, "zoom_reset"),
                                            SharedString::from(format!("{zoom}%")),
                                        )
                                        .size(ButtonSize::Xs)
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(move |_ev, w, app| z_reset(100, w, app)),
                                    )
                                    .child(
                                        Button::new(slot_id(&lb_id, "zoom_in"), "")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Outline)
                                            .icon(Lucide::ZoomIn)
                                            .disabled(zoom >= MAX_ZOOM_PERCENT)
                                            .on_click(move |_ev, w, app| {
                                                z_in(
                                                    clamp_zoom_percent(zoom + ZOOM_STEP_PERCENT),
                                                    w,
                                                    app,
                                                );
                                            }),
                                    )
                                    .child(
                                        Button::new(slot_id(&lb_id, "close"), "")
                                            .size(ButtonSize::Xs)
                                            .variant(ButtonVariant::Ghost)
                                            .icon(Lucide::X)
                                            .on_click(move |_ev, w, app| close_x(false, w, app)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(340.0))
                            .px_3()
                            .bg(theme.surface_sunken())
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                Button::new(slot_id(&lb_id, "prev"), "")
                                    .size(ButtonSize::Icon)
                                    .variant(ButtonVariant::Outline)
                                    .icon(Lucide::ChevronLeft)
                                    .disabled(total <= 1)
                                    .on_click(move |_ev, w, app| nav_prev(prev_idx, w, app)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(current_slide.render_preview(zoom, &theme)),
                            )
                            .child(
                                Button::new(slot_id(&lb_id, "next"), "")
                                    .size(ButtonSize::Icon)
                                    .variant(ButtonVariant::Outline)
                                    .icon(Lucide::ChevronRight)
                                    .disabled(total <= 1)
                                    .on_click(move |_ev, w, app| nav_next(next_idx, w, app)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .rounded_b_inner(theme.radius_xl())
                            .px_4()
                            .py_3()
                            .border_t_1()
                            .border_color(theme.border)
                            .bg(theme.card)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(current_slide.caption.unwrap_or_else(|| {
                                        SharedString::from("Click 100% to reset zoom level.")
                                    })),
                            )
                            .child(div().flex().items_center().gap_1p5().children(dots)),
                    );

                refine_style(panel, &content_style)
            })
    }
}
