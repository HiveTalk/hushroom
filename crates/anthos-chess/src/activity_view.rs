use std::sync::Arc;

use anthos_core::{ActiveTheme, ControlSize, Sizable, Space};
use anthos_icons::{Icon, Lucide};
use anthos_scroll::SmoothScrollViewport;
use anthos_ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Pressable, SegmentItem,
    SegmentedControl, Surface, SurfaceTone, Text,
};
use chess_core::{ClockState, Color, TimeControl};
use gpui::{
    canvas, div, prelude::*, px, size, AnyElement, App, AvailableSpace, Context, Entity,
    FontWeight, Render, Role, SharedString, Window,
};

use crate::board_view::render_board;
use crate::pieces::ChessPieceIcon;
use crate::state::{BoardStyle, ChessActivityState, GameMode, PieceStyle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityLayoutMetrics {
    pub stacked: bool,
    pub board_side_px: f32,
    pub board_col_w: f32,
    pub board_col_h: f32,
    pub side_panel_w: f32,
    pub gap_px: f32,
    pub pad_px: f32,
}

/// Computes responsive geometry for the chess board column and SAN sidebar across wide and compact viewports.
pub fn compute_activity_layout(avail_w: f32, avail_h: f32) -> ActivityLayoutMetrics {
    let w = avail_w.max(200.0);
    let h = avail_h.max(260.0);
    let stacked = w < 740.0;
    let pad_px = if w < 520.0 { 10.0 } else { 16.0 };
    let inner_w = (w - pad_px * 2.0).max(180.0);
    let inner_h = (h - pad_px * 2.0).max(240.0);

    if stacked {
        let gap_px = 12.0;
        let max_board_h = (inner_h * 0.56 - 112.0).max(180.0);
        let board_side_px = inner_w.min(max_board_h).clamp(180.0, 520.0);
        ActivityLayoutMetrics {
            stacked: true,
            board_side_px,
            board_col_w: inner_w,
            board_col_h: board_side_px + 114.0,
            side_panel_w: inner_w,
            gap_px,
            pad_px,
        }
    } else {
        let gap_px = 20.0;
        let side_panel_w = if inner_w < 900.0 { 300.0 } else { 336.0 };
        let board_col_w = (inner_w - side_panel_w - gap_px).max(200.0);
        let board_side_px = board_col_w
            .min((inner_h - 114.0).max(180.0))
            .clamp(180.0, 584.0);
        ActivityLayoutMetrics {
            stacked: false,
            board_side_px,
            board_col_w,
            board_col_h: inner_h,
            side_panel_w,
            gap_px,
            pad_px,
        }
    }
}

fn render_player_strip(
    state: &Entity<ChessActivityState>,
    side: Color,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let s = state.read(cx);
    let piece_style = s.piece_style;
    let mat = s.session.material();
    let name = match side {
        Color::White => s.white_name.clone(),
        Color::Black => s.black_name.clone(),
    };
    let captured = match side {
        Color::White => mat.captured_by_white,
        Color::Black => mat.captured_by_black,
    };
    let adv = match side {
        Color::White => mat.white_advantage,
        Color::Black => -mat.white_advantage,
    };
    let active_turn = !s.session.is_finished() && s.session.side_to_move() == side;
    let clock_ms = match side {
        Color::White => s.session.clocks.white_ms,
        Color::Black => s.session.clocks.black_ms,
    };
    let timed = matches!(s.session.time_control, TimeControl::Fischer { .. });

    let swatch = div()
        .size(px(14.0))
        .flex_shrink_0()
        .rounded(theme.control_radius(px(4.0)))
        .border_1()
        .border_color(theme.effective_border())
        .bg(if side == Color::White {
            if theme.is_dark {
                theme.foreground
            } else {
                theme.card
            }
        } else if theme.is_dark {
            theme.background
        } else {
            theme.foreground
        });

    let mut left_cluster = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .child(swatch)
        .child(Text::label(name).weight(FontWeight::SEMIBOLD).truncate());

    if !captured.is_empty() || adv > 0 {
        let mut cap_row = div().flex().items_center().gap_0p5();
        for piece in captured.into_iter().take(10) {
            cap_row = cap_row.child(
                ChessPieceIcon::new(!side, piece)
                    .piece_style(piece_style)
                    .size(px(16.0)),
            );
        }
        if adv > 0 {
            cap_row = cap_row.child(
                Text::metric(format!("+{adv}"))
                    .muted()
                    .text_xs()
                    .line_height(px(14.0))
                    .weight(FontWeight::SEMIBOLD)
                    .ml_1(),
            );
        }
        left_cluster = left_cluster.child(
            Surface::inset()
                .padding(Space::Xxs)
                .gap(Space::None)
                .w_auto()
                .flex_row()
                .items_center()
                .px_1p5()
                .py_0p5()
                .child(cap_row),
        );
    }

    let mut row = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(left_cluster);

    if timed {
        let low = active_turn && clock_ms < 20_000;
        let clock_text = Text::metric(ClockState::format_ms(clock_ms))
            .text_sm()
            .line_height(px(18.0))
            .color(if low {
                theme.destructive
            } else {
                theme.foreground
            });
        row = row.child(
            div()
                .flex_shrink_0()
                .px_2p5()
                .py_1()
                .rounded(theme.control_radius(theme.radius_sm()))
                .border_1()
                .border_color(if low {
                    theme.destructive
                } else {
                    theme.effective_border()
                })
                .bg(if active_turn {
                    theme.background
                } else {
                    theme.surface_sunken()
                })
                .child(clock_text),
        );
    } else if active_turn {
        row = row.child(Badge::new("Turn").variant(BadgeVariant::Default));
    }

    Surface::card()
        .padding(Space::Sm)
        .gap(Space::Xs)
        .when(active_turn, |sf| {
            sf.border_color(theme.primary)
                .bg(theme.status_active_surface())
        })
        .child(row)
        .into_any_element()
}

fn render_side_panel(
    state: &Entity<ChessActivityState>,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    stacked: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let s = state.read(cx);

    let mode_idx = GameMode::ALL
        .iter()
        .position(|m| *m == s.mode)
        .unwrap_or(0);
    let skill_idx = chess_core::BotSkill::ALL
        .iter()
        .position(|sk| *sk == s.bot_skill)
        .unwrap_or(1);
    let tc_idx = TimeControl::PRESETS
        .iter()
        .position(|(_, tc)| *tc == s.session.time_control)
        .unwrap_or(2);
    let style_idx = BoardStyle::ALL
        .iter()
        .position(|bs| *bs == s.board_style)
        .unwrap_or(0);
    let piece_style_idx = PieceStyle::ALL
        .iter()
        .position(|ps| *ps == s.piece_style)
        .unwrap_or(0);
    let piece_style = s.piece_style;

    let history = s.session.history().to_vec();
    let displayed_ply = s.session.displayed_ply();
    let outcome = s.session.outcome;
    let draw_offered_by = s.session.draw_offered_by;
    let bot_thinking = s.bot_thinking;
    let is_hushroom = s.mode == GameMode::HushroomRoom;
    let is_vs_bot = s.mode == GameMode::VsBot;
    let local_color = s.local_color;
    let show_coords = s.show_coords;
    let scroll_ent = s.move_scroll.clone();
    let total_plies = history.len();

    let mut status_banner: Option<AnyElement> = None;
    if let Some(out) = outcome {
        status_banner = Some(
            Surface::new()
                .tone(SurfaceTone::Accent)
                .padding(Space::Sm)
                .gap(Space::Xs)
                .border_color(theme.primary.opacity(0.5))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Text::caption(out.banner_text())
                                .weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(
                            Button::new("chess-banner-new", "Play Again")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Default)
                                .on_click({
                                    let st = state.clone();
                                    move |_, _, app| st.update(app, |st, cx| st.reset_game(cx))
                                }),
                        ),
                )
                .into_any_element(),
        );
    } else if bot_thinking {
        status_banner = Some(
            Surface::inset()
                .padding(Space::Sm)
                .gap(Space::Xs)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(Lucide::Bot).size(px(13.0)).color(theme.primary))
                        .child(Text::caption("CPU is calculating...").muted()),
                )
                .into_any_element(),
        );
    } else if let Some(offerer) = draw_offered_by {
        let st_acc = state.clone();
        status_banner = Some(
            Surface::muted()
                .padding(Space::Sm)
                .gap(Space::Xs)
                .border_color(theme.status_warning().opacity(0.45))
                .bg(theme.status_warning_surface())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(Text::caption(format!("{:?} offered a draw", offerer)))
                        .child(
                            Button::new("chess-accept-draw", "Accept")
                                .size(ButtonSize::Xs)
                                .variant(ButtonVariant::Default)
                                .on_click(move |_, _, app| {
                                    st_acc.update(app, |st, cx| st.offer_or_accept_draw(cx));
                                }),
                        ),
                )
                .into_any_element(),
        );
    }

    let mut moves_list = div().w_full().min_w_0().flex().flex_col().gap_0p5();
    if history.is_empty() {
        moves_list = moves_list.child(
            div()
                .py_4()
                .w_full()
                .flex()
                .justify_center()
                .child(Text::caption("Drag a piece or click squares to start playing.").muted()),
        );
    } else {
        for (pair_idx, pair) in history.chunks(2).enumerate() {
            let move_num = pair_idx + 1;
            let white = &pair[0];
            let black = pair.get(1);

            let mut row = div()
                .w_full()
                .min_w_0()
                .px_1()
                .py_0p5()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div().w(px(30.0)).flex_shrink_0().child(
                        Text::metric(format!("{move_num}."))
                            .muted()
                            .text_xs()
                            .line_height(px(16.0))
                            .weight(FontWeight::MEDIUM),
                    ),
                );

            let w_ply = white.ply;
            let st_w = state.clone();
            row = row.child(
                Pressable::new(SharedString::from(format!("ply-{w_ply}")))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!(
                        "Jump to move {move_num} White {}",
                        white.san
                    )))
                    .selected(displayed_ply == w_ply)
                    .px_2()
                    .py_0p5()
                    .rounded(theme.control_radius(theme.radius_xs()))
                    .on_click(move |_, _, app| {
                        st_w.update(app, |st, cx| {
                            st.session.set_view_ply(Some(w_ply));
                            cx.notify();
                        });
                    })
                    .child(
                        Text::code(white.san.clone())
                            .text_xs()
                            .line_height(px(16.0)),
                    ),
            );

            if let Some(b_rec) = black {
                let b_ply = b_rec.ply;
                let st_b = state.clone();
                row = row.child(
                    Pressable::new(SharedString::from(format!("ply-{b_ply}")))
                        .role(Role::Button)
                        .aria_label(SharedString::from(format!(
                            "Jump to move {move_num} Black {}",
                            b_rec.san
                        )))
                        .selected(displayed_ply == b_ply)
                        .px_2()
                        .py_0p5()
                        .rounded(theme.control_radius(theme.radius_xs()))
                        .on_click(move |_, _, app| {
                            st_b.update(app, |st, cx| {
                                st.session.set_view_ply(Some(b_ply));
                                cx.notify();
                            });
                        })
                        .child(
                            Text::code(b_rec.san.clone())
                                .text_xs()
                                .line_height(px(16.0)),
                        ),
                );
            }
            moves_list = moves_list.child(row);
        }
    }

    let scrub_bar = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            Button::new("chess-ply-start", "")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::ChevronsLeft)
                .disabled(total_plies == 0)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| {
                        st.update(app, |st, cx| {
                            st.session.set_view_ply(Some(0));
                            cx.notify();
                        });
                    }
                }),
        )
        .child(
            Button::new("chess-ply-prev", "")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::ChevronLeft)
                .disabled(displayed_ply == 0)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| {
                        st.update(app, |st, cx| {
                            let target = st.session.displayed_ply().saturating_sub(1);
                            st.session.set_view_ply(Some(target));
                            cx.notify();
                        });
                    }
                }),
        )
        .child(
            Button::new("chess-ply-next", "")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::ChevronRight)
                .disabled(displayed_ply >= total_plies)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| {
                        st.update(app, |st, cx| {
                            let target = st.session.displayed_ply() + 1;
                            st.session.set_view_ply(Some(target));
                            cx.notify();
                        });
                    }
                }),
        )
        .child(
            Button::new("chess-ply-end", "")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::ChevronsRight)
                .disabled(displayed_ply >= total_plies)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| {
                        st.update(app, |st, cx| {
                            st.session.set_view_ply(None);
                            cx.notify();
                        });
                    }
                }),
        );

    let header_row = div()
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
                .min_w_0()
                .child(
                    ChessPieceIcon::new(Color::White, chess_core::Piece::Knight)
                        .piece_style(piece_style)
                        .size(px(22.0)),
                )
                .child(Text::title("Chess Activity").text_sm().truncate()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(Badge::new("NIP-64 · E2EE").variant(BadgeVariant::Outline))
                .children(on_close.map(|cb| {
                    Button::new("chess-close-btn", "")
                        .size(ButtonSize::Icon)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::X)
                        .on_click(move |_, win, app| cb(win, app))
                })),
        );

    let mut config_stack = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            SegmentedControl::new("chess-mode-seg")
                .items(GameMode::ALL.iter().map(|m| SegmentItem::new(m.label(), m.label())))
                .selected(mode_idx)
                .full_width(true)
                .with_control_size(ControlSize::Xs)
                .on_select({
                    let st = state.clone();
                    move |idx, _, app| {
                        if let Some(&m) = GameMode::ALL.get(idx) {
                            st.update(app, |st, cx| st.set_mode(m, cx));
                        }
                    }
                }),
        );

    if is_vs_bot {
        config_stack = config_stack
            .child(
                SegmentedControl::new("chess-skill-seg")
                    .items(
                        chess_core::BotSkill::ALL
                            .iter()
                            .map(|sk| SegmentItem::new(sk.label(), sk.label())),
                    )
                    .selected(skill_idx)
                    .full_width(true)
                    .with_control_size(ControlSize::Xs)
                    .on_select({
                        let st = state.clone();
                        move |idx, _, app| {
                            if let Some(&sk) = chess_core::BotSkill::ALL.get(idx) {
                                st.update(app, |st, cx| st.set_bot_skill(sk, cx));
                            }
                        }
                    }),
            )
            .child(
                Button::new(
                    "chess-side-btn",
                    if local_color == Color::White {
                        "Playing White (Swap Side)"
                    } else {
                        "Playing Black (Swap Side)"
                    },
                )
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .icon(Lucide::ArrowUpDown)
                .full_width(true)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.swap_sides(cx))
                }),
            );
    }

    config_stack = config_stack
        .child(
            SegmentedControl::new("chess-clock-seg")
                .items(TimeControl::PRESETS.iter().map(|(lbl, _)| SegmentItem::new(*lbl, *lbl)))
                .selected(tc_idx)
                .full_width(true)
                .with_control_size(ControlSize::Xs)
                .on_select({
                    let st = state.clone();
                    move |idx, _, app| {
                        if let Some(&(_, tc)) = TimeControl::PRESETS.get(idx) {
                            st.update(app, |st, cx| st.set_time_control(tc, cx));
                        }
                    }
                }),
        )
        .child(
            SegmentedControl::new("chess-piece-style-seg")
                .items(PieceStyle::ALL.iter().map(|ps| SegmentItem::new(ps.label(), ps.label())))
                .selected(piece_style_idx)
                .full_width(true)
                .with_control_size(ControlSize::Xs)
                .on_select({
                    let st = state.clone();
                    move |idx, _, app| {
                        if let Some(&ps) = PieceStyle::ALL.get(idx) {
                            st.update(app, |st, cx| {
                                st.piece_style = ps;
                                cx.notify();
                            });
                        }
                    }
                }),
        )
        .child(
            SegmentedControl::new("chess-board-style-seg")
                .items(BoardStyle::ALL.iter().map(|b| SegmentItem::new(b.label(), b.label())))
                .selected(style_idx)
                .full_width(true)
                .with_control_size(ControlSize::Xs)
                .on_select({
                    let st = state.clone();
                    move |idx, _, app| {
                        if let Some(&bs) = BoardStyle::ALL.get(idx) {
                            st.update(app, |st, cx| {
                                st.board_style = bs;
                                cx.notify();
                            });
                        }
                    }
                }),
        );

    let board_toggles = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            Pressable::new("chess-coords-toggle")
                .role(Role::Switch)
                .aria_label("Toggle algebraic board coordinates")
                .selected(show_coords)
                .px_2()
                .py_1()
                .rounded(theme.control_radius(theme.radius_sm()))
                .border_1()
                .border_color(theme.effective_border())
                .flex()
                .items_center()
                .gap_1p5()
                .on_click({
                    let st = state.clone();
                    move |_, _, app| {
                        st.update(app, |st, cx| {
                            st.show_coords = !st.show_coords;
                            cx.notify();
                        });
                    }
                })
                .child(Icon::new(Lucide::LayoutGrid).size(px(12.0)).color(if show_coords {
                    theme.primary
                } else {
                    theme.muted_foreground
                }))
                .child(Text::caption(if show_coords {
                    "Coords: On"
                } else {
                    "Coords: Off"
                })),
        )
        .child(
            Text::metric(format!("{displayed_ply}/{total_plies} plies"))
                .muted()
                .text_xs()
                .line_height(px(16.0))
                .weight(FontWeight::MEDIUM),
        );

    let action_grid = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .child(
            Button::new("chess-new-btn", "New")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Default)
                .icon(Lucide::Play)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.reset_game(cx))
                }),
        )
        .child(
            Button::new("chess-flip-btn", "Flip")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .icon(Lucide::ArrowUpDown)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.flip_board(cx))
                }),
        )
        .child(
            Button::new("chess-undo-btn", "Undo")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .icon(Lucide::RotateCcw)
                .disabled(is_hushroom || total_plies == 0)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.undo(cx))
                }),
        )
        .child(
            Button::new("chess-draw-btn", "Draw")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .disabled(outcome.is_some())
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.offer_or_accept_draw(cx))
                }),
        )
        .child(
            Button::new("chess-resign-btn", "Resign")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Destructive)
                .icon(Lucide::Flag)
                .disabled(outcome.is_some())
                .on_click({
                    let st = state.clone();
                    move |_, _, app| st.update(app, |st, cx| st.resign(cx))
                }),
        );

    let export_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            Button::new("chess-share-nip64", "Post NIP-64")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Outline)
                .icon(Lucide::Share2)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| ChessActivityState::share_nip64_entity(&st, app)
                }),
        )
        .child(
            Button::new("chess-copy-fen", "Copy FEN")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::Copy)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| ChessActivityState::copy_fen(&st, app)
                }),
        )
        .child(
            Button::new("chess-copy-pgn", "Copy PGN")
                .size(ButtonSize::Xs)
                .variant(ButtonVariant::Ghost)
                .icon(Lucide::Copy)
                .on_click({
                    let st = state.clone();
                    move |_, _, app| ChessActivityState::copy_pgn(&st, app)
                }),
        );

    let controls_surface = Surface::card()
        .padding(Space::Md)
        .gap(Space::Md)
        .child(header_row)
        .children(status_banner)
        .child(config_stack)
        .child(board_toggles)
        .child(action_grid);

    let moves_viewport = div()
        .w_full()
        .min_w_0()
        .when(!stacked, |d| d.flex_1().min_h_0())
        .when(stacked, |d| d.h(px(210.0)))
        .child(SmoothScrollViewport::new("chess-moves-scroll", &scroll_ent).child(moves_list));

    let moves_surface = Surface::card()
        .padding(Space::Md)
        .gap(Space::Sm)
        .when(!stacked, |s| s.flex_1().min_h_0())
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(Text::label("Moves (SAN)").weight(FontWeight::SEMIBOLD))
                .child(scrub_bar),
        )
        .child(moves_viewport)
        .child(export_row);

    div()
        .w_full()
        .min_w_0()
        .when(!stacked, |d| d.h_full().min_h_0())
        .flex()
        .flex_col()
        .gap_3()
        .child(controls_surface)
        .child(moves_surface)
        .into_any_element()
}

/// Renders the drop-in Anthos / Hushroom Chess Activity (`board + player bars + SAN move sidebar`).
pub fn render_chess_activity(
    state: &Entity<ChessActivityState>,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let s = state.read(cx);
    let top_side = if s.flipped { Color::White } else { Color::Black };
    let bottom_side = !top_side;
    let activity_scroll = s.activity_scroll.clone();

    let top_strip = render_player_strip(state, top_side, cx);
    let bottom_strip = render_player_strip(state, bottom_side, cx);
    let board_el = render_board(state, cx);
    let state_for_panel = state.clone();

    div()
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(theme.background)
        .child(
            canvas(
                move |bounds, window, cx| {
                    let avail_w = f32::from(bounds.size.width).max(200.0);
                    let avail_h = f32::from(bounds.size.height).max(260.0);
                    let layout = compute_activity_layout(avail_w, avail_h);
                    let side_panel =
                        render_side_panel(&state_for_panel, on_close, layout.stacked, cx);

                    let board_stack = div()
                        .w(px(layout.board_side_px))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(top_strip)
                        .child(
                            div()
                                .w(px(layout.board_side_px))
                                .h(px(layout.board_side_px))
                                .child(board_el),
                        )
                        .child(bottom_strip);

                    let mut root_el = if layout.stacked {
                        let stacked_content = div()
                            .w(px(avail_w))
                            .p(px(layout.pad_px))
                            .bg(theme.background)
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(layout.gap_px))
                            .child(board_stack)
                            .child(div().w_full().min_w_0().child(side_panel));

                        div()
                            .w(px(avail_w))
                            .h(px(avail_h))
                            .bg(theme.background)
                            .child(
                                SmoothScrollViewport::new(
                                    "chess-activity-scroll",
                                    &activity_scroll,
                                )
                                .child(stacked_content),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .w(px(avail_w))
                            .h(px(avail_h))
                            .p(px(layout.pad_px))
                            .bg(theme.background)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(layout.gap_px))
                            .child(
                                div()
                                    .w(px(layout.board_col_w))
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(board_stack),
                            )
                            .child(
                                div()
                                    .w(px(layout.side_panel_w))
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(side_panel),
                            )
                            .into_any_element()
                    };

                    let space = size(
                        AvailableSpace::Definite(px(avail_w)),
                        AvailableSpace::Definite(px(avail_h)),
                    );
                    root_el.prepaint_as_root(bounds.origin, space, window, cx);
                    root_el
                },
                move |_bounds, mut prepped, window, cx| {
                    prepped.paint(window, cx);
                },
            )
            .size_full(),
        )
        .into_any_element()
}

pub struct ChessActivityView {
    pub state: Entity<ChessActivityState>,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl ChessActivityView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let state = cx.new(ChessActivityState::new);
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            on_close: None,
        }
    }

    pub fn with_state(state: Entity<ChessActivityState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            on_close: None,
        }
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }
}

impl Render for ChessActivityView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_chess_activity(&self.state, self.on_close.clone(), cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_layout_uses_side_by_side_on_desktop_and_stacks_on_compact() {
        let desktop = compute_activity_layout(1100.0, 740.0);
        assert!(!desktop.stacked);
        assert_eq!(desktop.side_panel_w, 336.0);
        assert!(desktop.board_side_px >= 480.0 && desktop.board_side_px <= 584.0);

        let medium = compute_activity_layout(820.0, 680.0);
        assert!(!medium.stacked);
        assert_eq!(medium.side_panel_w, 300.0);
        assert!(medium.board_side_px <= medium.board_col_w);

        let compact = compute_activity_layout(390.0, 640.0);
        assert!(compact.stacked);
        assert!(compact.board_side_px >= 180.0);
        assert!(compact.board_side_px <= compact.board_col_w);
        assert_eq!(compact.side_panel_w, compact.board_col_w);
    }
}
