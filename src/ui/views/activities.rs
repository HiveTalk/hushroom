//! Centered Activities Launcher Modal (`Start an Activity`) and activity catalog.
//!
//! Launches built-in shared call/channel activities (starting with NIP-64 / `cozy-chess` Chess).

use anthos_chess::{BoardStyle, ChessPieceIcon, PieceStyle, board_texture::board_texture};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{ControlSize, ModalLayout, ModalPortal, Sizable};
use anthos_scroll::SmoothScrollViewport;
use anthos_ui::{EmptyState, SearchInput};
use chess_core::{Color, Piece};
use gpui::{
    App, Corners, Entity, FontWeight, MouseButton, SharedString, Window, canvas, div, hsla,
    linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::ui::{
    store::UmbraStore,
    theme::UmbraPalette,
    views::common::attach_tooltip,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub badge: &'static str,
    pub keywords: &'static str,
}

pub const ACTIVITIES_CATALOG: &[ActivityEntry] = &[ActivityEntry {
    id: "chess",
    title: "Chess",
    subtitle: "vs CPU, Local 2P & NIP-64 MLS",
    badge: "NIP-64 · E2EE",
    keywords: "chess board strategy cpu pgn nip64 nostr",
}];

/// Case-insensitive substring filter over the available Activities catalog.
pub fn matching_activities(query: &str) -> Vec<&'static ActivityEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return ACTIVITIES_CATALOG.iter().collect();
    }
    ACTIVITIES_CATALOG
        .iter()
        .filter(|entry| {
            entry.title.to_ascii_lowercase().contains(&q)
                || entry.subtitle.to_ascii_lowercase().contains(&q)
                || entry.badge.to_ascii_lowercase().contains(&q)
                || entry.keywords.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

fn activity_squircle(id: &str, size_px: f32) -> gpui::AnyElement {
    let icon_sz = (size_px * 0.64).round();
    match id {
        "chess" => div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .rounded(px((size_px * 0.25).clamp(8.0, 14.0)))
            .bg(linear_gradient(
                145.0,
                linear_color_stop(hsla(246.0 / 360.0, 0.68, 0.58, 1.0), 0.0),
                linear_color_stop(hsla(158.0 / 360.0, 0.58, 0.36, 1.0), 1.0),
            ))
            .border_1()
            .border_color(hsla(0.0, 0.0, 1.0, 0.18))
            .flex()
            .items_center()
            .justify_center()
            .child(
                ChessPieceIcon::new(Color::White, Piece::Knight)
                    .piece_style(PieceStyle::Sculpted)
                    .size(px(icon_sz)),
            )
            .into_any_element(),
        _ => div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .rounded(px((size_px * 0.25).clamp(8.0, 14.0)))
            .bg(hsla(230.0 / 360.0, 0.2, 0.28, 1.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(Lucide::Rocket)
                    .size(px(icon_sz * 0.72))
                    .color(gpui::white()),
            )
            .into_any_element(),
    }
}

fn launch_activity_by_id(id: &str, store: &mut UmbraStore, cx: &mut gpui::Context<UmbraStore>) {
    match id {
        "chess" => store.launch_chess_activity(None, cx),
        _ => {}
    }
}

pub fn render_activities_modal(
    store: &Entity<UmbraStore>,
    _window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let (is_open, search_input, scroll_ent, recent_ids, query) = {
        let s = store.read(cx);
        if !s.activities_modal_open {
            return div().into_any_element();
        }
        let q = s.activities_search_input.read(cx).content.to_string();
        (
            s.activities_modal_open,
            s.activities_search_input.clone(),
            s.activities_scroll.clone(),
            s.layout.effective_recent_activities(),
            q,
        )
    };
    if !is_open {
        return div().into_any_element();
    }

    let p = cx.global::<UmbraPalette>().clone();
    let matches = matching_activities(&query);
    let recents: Vec<&'static ActivityEntry> = if query.trim().is_empty() {
        recent_ids
            .iter()
            .filter_map(|rid| ACTIVITIES_CATALOG.iter().find(|e| e.id == rid.as_str()))
            .collect()
    } else {
        Vec::new()
    };

    let st_close = store.clone();
    let st_search = store.clone();
    let st_submit = store.clone();
    let first_match_id = matches.first().map(|e| e.id);
    let store_cards = store.clone();
    let store_recents = store.clone();
    let p_modal = p.clone();

    ModalPortal::new("activities-launcher-modal")
        .open(true)
        .layout(ModalLayout::Centered)
        .priority(30)
        .on_open_change(move |open, _, cx| {
            if !open {
                st_close.update(cx, |s, cx| {
                    s.activities_modal_open = false;
                    cx.notify();
                });
            }
        })
        .content(move |_, _| {
            let mut body = div()
                .id("activities-modal-card")
                .w(px(540.0))
                .max_w_full()
                .max_h(px(620.0))
                .rounded(px(16.0))
                .bg(p_modal.panel)
                .border_1()
                .border_color(p_modal.line)
                .shadow_2xl()
                .p_4()
                .flex()
                .flex_col()
                .gap_4()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(
                    SearchInput::new("activities-search-input")
                        .state(&search_input)
                        .with_control_size(ControlSize::Sm)
                        .placeholder("Search")
                        .clearable(true)
                        .on_change({
                            let st_s = st_search.clone();
                            move |_, _, cx| {
                                st_s.update(cx, |_, cx| cx.notify());
                            }
                        })
                        .on_submit({
                            let st_sub = st_submit.clone();
                            move |_, _, cx| {
                                if let Some(id) = first_match_id {
                                    st_sub.update(cx, |s, cx| launch_activity_by_id(id, s, cx));
                                }
                            }
                        }),
                );

            if !recents.is_empty() {
                let mut rec_row = div().w_full().flex().items_center().gap_3();
                for entry in &recents {
                    let eid = entry.id;
                    let st_rec = store_recents.clone();
                    rec_row = rec_row.child(attach_tooltip(
                        div()
                            .id(SharedString::from(format!("activity-recent-{eid}")))
                            .p_0p5()
                            .rounded(px(15.0))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .hover(|st| st.border_color(p_modal.accent.opacity(0.8)))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                st_rec.update(cx, |s, cx| launch_activity_by_id(eid, s, cx));
                            })
                            .child(activity_squircle(eid, 52.0)),
                        SharedString::from(format!("tip-activity-recent-{eid}")),
                        entry.title,
                    ));
                }

                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p_modal.text)
                                .child("Recents"),
                        )
                        .child(rec_row),
                );
            }

            let grid_or_empty: gpui::AnyElement = if matches.is_empty() {
                div()
                    .w_full()
                    .h(px(210.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        EmptyState::new("No Matching Activities")
                            .description("Try searching for \"Chess\""),
                    )
                    .into_any_element()
            } else {
                let mut grid = div().w_full().grid().grid_cols(2).gap_3();
                for entry in matches {
                    let eid = entry.id;
                    let st_card = store_cards.clone();
                    let tex = board_texture(BoardStyle::Walnut);
                    let hero = div()
                        .w_full()
                        .h(px(124.0))
                        .relative()
                        .overflow_hidden()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, _| {
                                    if bounds.size.width <= px(0.0)
                                        || bounds.size.height <= px(0.0)
                                    {
                                        return;
                                    }
                                    let _ = window.paint_image(
                                        bounds,
                                        bounds,
                                        Corners::default(),
                                        tex.clone(),
                                        0,
                                        false,
                                    );
                                },
                            )
                            .size_full(),
                        )
                        .child(
                            div().size_full().absolute().inset_0().bg(linear_gradient(
                                180.0,
                                linear_color_stop(hsla(0.0, 0.0, 0.0, 0.16), 0.0),
                                linear_color_stop(hsla(0.0, 0.0, 0.0, 0.56), 1.0),
                            )),
                        )
                        .child(
                            div()
                                .size_full()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .child(
                                    ChessPieceIcon::new(Color::White, Piece::Knight)
                                        .piece_style(PieceStyle::Sculpted)
                                        .size(px(62.0)),
                                )
                                .child(
                                    ChessPieceIcon::new(Color::Black, Piece::Queen)
                                        .piece_style(PieceStyle::Sculpted)
                                        .size(px(56.0)),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_2()
                                .right_2()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(hsla(0.0, 0.0, 0.96, 0.94))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(gpui::black())
                                .child(entry.badge),
                        );

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("activity-card-{eid}")))
                            .w_full()
                            .min_w_0()
                            .rounded(px(12.0))
                            .overflow_hidden()
                            .bg(p_modal.sunken)
                            .border_1()
                            .border_color(p_modal.line)
                            .hover(move |st| {
                                st.bg(p_modal.hover).border_color(p_modal.accent.opacity(0.75))
                            })
                            .flex()
                            .flex_col()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                st_card.update(cx, |s, cx| launch_activity_by_id(eid, s, cx));
                            })
                            .child(hero)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .px_3()
                                    .py_2p5()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .child(activity_squircle(eid, 36.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p_modal.text)
                                                    .truncate()
                                                    .child(entry.title),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p_modal.muted)
                                                    .truncate()
                                                    .child(entry.subtitle),
                                            ),
                                    ),
                            ),
                    );
                }
                div()
                    .w_full()
                    .h(px(230.0))
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        SmoothScrollViewport::new("activities-grid-scroll", &scroll_ent)
                            .child(grid),
                    )
                    .into_any_element()
            };

            body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p_modal.text)
                            .child("Activities"),
                    )
                    .child(grid_or_empty),
            )
        })
        .into_any_element()
}
