use std::sync::Arc;

use anthos_core::Theme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use anthos_ui::{Badge, Button, ButtonSize, ButtonVariant, Switch, SwitchSize};
use gpui::{
    div, prelude::*, px, App, ClickEvent, ElementId, Entity, FontWeight, Pixels, SharedString,
    Window,
};

use super::chrome::render_tool_drawer;
use super::model::{McpServerEntry, McpServerStatus};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_server_card(
    list_id: &ElementId,
    orig_idx: usize,
    srv: &McpServerEntry,
    is_open: bool,
    expanded_state: &Entity<Vec<usize>>,
    on_toggle_server: &Option<Arc<dyn Fn(usize, bool, &mut Window, &mut App) + 'static>>,
    on_reconnect: &Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    outer_r: Pixels,
    theme: &Theme,
) -> gpui::AnyElement {
    let tool_len = srv.tools.len();

    let status_dot_color = match srv.status {
        McpServerStatus::Connected => theme.status_success(),
        McpServerStatus::Degraded => theme.status_warning(),
        McpServerStatus::Disconnected => theme.muted_foreground,
        McpServerStatus::AuthRequired => theme.destructive,
    };

    let latency_pill = srv.latency_ms.map(|ms| {
        let is_slow = ms >= 120;
        div()
            .flex_shrink_0()
            .px_2()
            .py_0p5()
            .rounded(theme.radius_sm())
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_sunken())
            .text_xs()
            .font_family(theme.font_mono.clone())
            .text_color(if is_slow {
                theme.status_warning()
            } else {
                theme.muted_foreground
            })
            .child(SharedString::from(format!("{ms}ms")))
    });

    // Tool drawer toggle chip
    let exp_click = expanded_state.clone();
    let ghost_hover = theme.ghost_hover();
    let drawer_btn = div()
        .id(child_id(list_id, "drawer_toggle", orig_idx))
        .flex_shrink_0()
        .h(px(26.0))
        .px_2p5()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(if is_open {
            theme.primary.opacity(0.45)
        } else {
            theme.border
        })
        .bg(if is_open {
            theme.primary.opacity(0.10)
        } else {
            theme.surface_sunken()
        })
        .hover(move |s| s.bg(ghost_hover))
        .flex()
        .items_center()
        .gap_1p5()
        .on_click(move |_: &ClickEvent, _, app| {
            exp_click.update(app, |list, app| {
                if let Some(pos) = list.iter().position(|&x| x == orig_idx) {
                    list.remove(pos);
                } else {
                    list.push(orig_idx);
                }
                app.notify();
            });
        })
        .child(
            div().flex_shrink_0().child(
                Icon::new(Lucide::Wrench)
                    .size(px(12.0))
                    .color(theme.muted_foreground),
            ),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .whitespace_nowrap()
                .child(SharedString::from(format!("{tool_len} tools"))),
        )
        .child(
            div().flex_shrink_0().child(
                Icon::new(if is_open {
                    Lucide::ChevronUp
                } else {
                    Lucide::ChevronDown
                })
                .size(px(12.0))
                .color(theme.muted_foreground),
            ),
        );

    // Reconnect / Refresh action button
    let needs_repair = matches!(
        srv.status,
        McpServerStatus::Disconnected | McpServerStatus::AuthRequired
    );
    let recon_cb = on_reconnect.clone();
    let recon_btn = Button::new(
        child_id(list_id, "reconnect", orig_idx),
        if needs_repair { "Reconnect" } else { "" },
    )
    .size(ButtonSize::Xs)
    .variant(if needs_repair {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Outline
    })
    .icon(Lucide::RefreshCw)
    .on_click(move |_, win, app| {
        if let Some(ref cb) = recon_cb {
            cb(orig_idx, win, app);
        }
    });

    // Enable / Disable Switch
    let mut switch = Switch::new(child_id(list_id, "enable_sw", orig_idx)).size(SwitchSize::Sm);
    if let Some(toggle_cb) = on_toggle_server {
        let cb = toggle_cb.clone();
        switch = switch
            .checked(srv.enabled)
            .on_checked_change(move |next, win, app| {
                cb(orig_idx, next, win, app);
            });
    } else {
        switch = switch.default_checked(srv.enabled);
    }

    let top_row = div()
        .w_full()
        .min_w_0()
        .p_4()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .size(px(34.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_md())
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.surface_sunken())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(srv.transport.icon())
                                .size(px(16.0))
                                .color(if srv.enabled {
                                    status_dot_color
                                } else {
                                    theme.muted_foreground
                                }),
                        ),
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
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if srv.enabled {
                                            theme.foreground
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .truncate()
                                        .child(srv.name.clone()),
                                )
                                .child(
                                    div().flex_shrink_0().child(
                                        Badge::new(srv.status.label())
                                            .variant(srv.status.badge_variant())
                                            .dot(true),
                                    ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(Badge::mono(srv.transport.label())),
                                )
                                .children(latency_pill),
                        )
                        .children(srv.endpoint.clone().map(|ep| {
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .font_family(theme.font_mono.clone())
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(ep)
                        }))
                        .children(srv.status_note.clone().map(|note| {
                            let note_color = match srv.status {
                                McpServerStatus::AuthRequired => theme.destructive,
                                McpServerStatus::Degraded => theme.status_warning(),
                                _ => theme.muted_foreground,
                            };
                            div()
                                .w_full()
                                .min_w_0()
                                .mt_0p5()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div().flex_shrink_0().child(
                                        Icon::new(srv.status.icon())
                                            .size(px(12.0))
                                            .color(note_color),
                                    ),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(note_color)
                                        .truncate()
                                        .child(note),
                                )
                        })),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .child(drawer_btn)
                .child(recon_btn)
                .child(switch),
        );

    let drawer = is_open.then(|| render_tool_drawer(list_id, orig_idx, srv, outer_r, theme));

    div()
        .id(child_id(list_id, "srv_card", orig_idx))
        .w_full()
        .min_w_0()
        .rounded(outer_r)
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .text_color(theme.card_foreground)
        .shadow_xs()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(top_row)
        .children(drawer)
        .into_any_element()
}
