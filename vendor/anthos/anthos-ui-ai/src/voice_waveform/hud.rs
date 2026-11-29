use anthos_core::{StyledExt, Theme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use anthos_ui::{Badge, BadgeVariant};
use gpui::{
    div, prelude::*, px, AnyElement, ElementId, FontWeight, Hsla, IntoElement, SharedString,
};

use super::dsp::VoiceState;
use super::view::{EndSessionCallback, MuteToggleCallback};

pub(super) struct VoiceHudParams {
    pub(super) id: ElementId,
    pub(super) state: VoiceState,
    pub(super) bar_count: usize,
    pub(super) muted: bool,
    pub(super) bar_color: Hsla,
    pub(super) session_label: Option<SharedString>,
    pub(super) elapsed_label: Option<SharedString>,
    pub(super) on_toggle_mute: Option<MuteToggleCallback>,
    pub(super) on_end_session: Option<EndSessionCallback>,
    pub(super) wave_canvas: AnyElement,
}

pub(super) fn render_voice_hud(params: VoiceHudParams, theme: &Theme) -> AnyElement {
    let card_radius = theme.radius_xl();
    let title = params
        .session_label
        .unwrap_or_else(|| SharedString::new_static("Voice Session"));
    let elapsed = params
        .elapsed_label
        .unwrap_or_else(|| SharedString::new_static("00:00"));
    let is_muted = params.muted;
    let state = params.state;
    let bar_count = params.bar_count;
    let bar_color = params.bar_color;

    let header = div()
        .flex_row_bounded()
        .justify_between()
        .gap_2p5()
        .px_4()
        .py_2p5()
        .rounded_t_inner(card_radius)
        .bg(theme.surface_sunken())
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(if is_muted {
                        Lucide::MicOff
                    } else {
                        state.icon()
                    })
                    .size(px(15.0))
                    .color(if is_muted {
                        theme.destructive
                    } else {
                        bar_color
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .truncate()
                        .child(title),
                )
                .child(
                    Badge::new(if is_muted {
                        "Muted"
                    } else {
                        state.label()
                    })
                    .variant(if is_muted {
                        BadgeVariant::Destructive
                    } else {
                        state.badge_variant()
                    }),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px_2()
                .py_0p5()
                .rounded(theme.radius_sm())
                .bg(theme.card)
                .border_1()
                .border_color(theme.border)
                .font_family(theme.font_mono.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(elapsed),
        );

    let stage = div()
        .w_full()
        .min_w_0()
        .px_4()
        .py_3()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(params.wave_canvas)
        .child(
            div()
                .flex_row_bounded()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(state.status_hint(is_muted)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(theme.font_mono.clone())
                        .child(SharedString::from(format!("{bar_count} bars"))),
                ),
        );

    let mut controls_right = div().flex_shrink_0().flex().items_center().gap_2();

    let mute_id = slot_id(&params.id, "btn-mute");
    let on_mute = params.on_toggle_mute;
    let ghost_hover = theme.ghost_hover();
    let mut mute_btn = div()
        .id(mute_id)
        .h(px(30.0))
        .px_2p5()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(if is_muted {
            theme.destructive.opacity(0.5)
        } else {
            theme.border
        })
        .bg(if is_muted {
            theme.destructive.opacity(if theme.is_dark { 0.18 } else { 0.10 })
        } else {
            theme.card
        })
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if is_muted {
            theme.destructive
        } else {
            theme.foreground
        })
        .child(
            Icon::new(if is_muted {
                Lucide::MicOff
            } else {
                Lucide::Mic
            })
            .size(px(13.5))
            .color(if is_muted {
                theme.destructive
            } else {
                theme.muted_foreground
            }),
        )
        .child(if is_muted { "Unmute" } else { "Mute" });

    if let Some(cb) = on_mute {
        mute_btn = mute_btn
            .hover(move |s| s.bg(ghost_hover))
            .on_click(move |_, window, app| {
                cb(!is_muted, window, app);
            });
    } else {
        mute_btn = mute_btn.opacity(0.65);
    }
    controls_right = controls_right.child(mute_btn);

    if let Some(end_cb) = params.on_end_session {
        let end_btn = div()
            .id(slot_id(&params.id, "btn-end"))
            .h(px(30.0))
            .px_2p5()
            .rounded(theme.radius_md())
            .bg(theme.destructive)
            .text_color(theme.destructive_foreground)
            .hover(|s| s.opacity(0.9))
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(move |ev, window, app| {
                end_cb(ev, window, app);
            })
            .child(
                Icon::new(Lucide::PhoneOff)
                    .size(px(13.5))
                    .color(theme.destructive_foreground),
            )
            .child("End");
        controls_right = controls_right.child(end_btn);
    }

    let footer = div()
        .flex_row_bounded()
        .justify_between()
        .gap_2()
        .px_4()
        .py_2p5()
        .rounded_b_inner(card_radius)
        .bg(theme.surface_sunken())
        .border_t_1()
        .border_color(theme.border)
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
                    Icon::new(Lucide::Headphones)
                        .size(px(13.0))
                        .color(theme.muted_foreground),
                )
                .child(div().truncate().child("24 kHz PCM · Echo cancellation")),
        )
        .child(controls_right);

    div()
        .id(params.id)
        .w_full()
        .min_w_0()
        .surface_card(theme)
        .flex()
        .flex_col()
        .child(header)
        .child(stage)
        .child(footer)
        .into_any_element()
}
