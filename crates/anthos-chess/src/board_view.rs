use std::collections::HashSet;

use anthos_core::{popover_shadow, ActiveTheme};
use anthos_primitives::{DragAxis, PointerDrag};
use anthos_ui::Pressable;
use chess_core::{legal_targets_for_square, File, Piece, Rank, Square};
use gpui::{
    canvas, div, point, prelude::*, px, relative, size, AnyElement, App, Bounds, Corners,
    CursorStyle, Entity, FontWeight, Hsla, MouseButton, Pixels, Rgba, Role,
};

use crate::board_texture::{board_texture, check_glow_sprite};
use crate::pieces::{paint_piece_sprite, ChessPieceIcon};
use crate::state::ChessActivityState;

fn promo_aria_label(piece: Piece) -> &'static str {
    match piece {
        Piece::Queen => "Promote to Queen",
        Piece::Rook => "Promote to Rook",
        Piece::Bishop => "Promote to Bishop",
        Piece::Knight => "Promote to Knight",
        _ => "Promote pawn",
    }
}

fn rgba_a(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
    .into()
}

fn square_screen_coords(sq: Square, flipped: bool) -> (usize, usize) {
    let f = sq.file() as usize;
    let r = sq.rank() as usize;
    let col = if flipped { 7 - f } else { f };
    let row = if flipped { r } else { 7 - r };
    (col, row)
}

pub fn render_board(state: &Entity<ChessActivityState>, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let s = state.read(cx);
    let board = s.session.displayed_board().clone();
    let flipped = s.flipped;
    let board_style = s.board_style;
    let piece_style = s.piece_style;
    let selected = s.selected;
    let drag = s.drag;
    let hover_sq = s.hover_sq;
    let pending_promo = s.pending_promotion;
    let show_coords = s.show_coords;
    let last_squares = s.session.last_played_squares();
    let side_to_move = board.side_to_move();
    let king_sq_in_check = if !board.checkers().is_empty() {
        Some(board.king(side_to_move))
    } else {
        None
    };

    let active_anim = s.last_anim.filter(|a| {
        !s.session.is_viewing_history()
            && (a.started_at.elapsed().as_millis() as u64) < a.duration_ms
            && board.piece_on(a.to).is_some()
    });

    let mut quiet_targets = HashSet::new();
    let mut capture_targets = HashSet::new();
    let highlight_from = drag.map(|d| d.from).or(selected);
    if let Some(from) = highlight_from
        && s.can_interact_with_side(side_to_move)
    {
        for t in legal_targets_for_square(&board, from) {
            if t.is_capture {
                capture_targets.insert(t.display_to);
            } else {
                quiet_targets.insert(t.display_to);
            }
        }
    }

    let bounds_cell = s.board_bounds.clone();
    let board_img = board_texture(board_style);
    let surface_canvas = canvas(
        move |bounds: Bounds<Pixels>, _, _| {
            bounds_cell.set(Some(bounds));
            bounds
        },
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let _ = window.paint_image(
                bounds,
                bounds,
                Corners::default(),
                board_img.clone(),
                0,
                false,
            );
        },
    )
    .size_full();

    let mut rows = div().size_full().min_w_0().flex().flex_col();
    for display_row in 0..8usize {
        let rank_idx = if flipped { display_row } else { 7 - display_row };
        let rank = Rank::ALL[rank_idx];
        let mut row_el = div().flex_1().w_full().min_w_0().min_h_0().flex();

        for display_col in 0..8usize {
            let file_idx = if flipped { 7 - display_col } else { display_col };
            let file = File::ALL[file_idx];
            let sq = Square::new(file, rank);
            let is_light = (display_row + display_col) % 2 == 0;
            let is_hovered_target =
                drag.is_some_and(|d| d.moved) && hover_sq == Some(sq)
                    && (quiet_targets.contains(&sq) || capture_targets.contains(&sq));

            let highlight = if selected == Some(sq) || drag.is_some_and(|d| d.from == sq) {
                Some(rgba_a(245, 200, 72, 0.42))
            } else if last_squares.is_some_and(|(a, b)| a == sq || b == sq) {
                Some(rgba_a(235, 194, 70, 0.28))
            } else {
                None
            };

            let piece_here = board
                .piece_on(sq)
                .and_then(|p| board.color_on(sq).map(|c| (c, p)));
            let hidden_by_drag = drag.is_some_and(|d| d.moved && d.from == sq);
            let hidden_by_anim = active_anim.is_some_and(|a| a.to == sq);

            let mut cell = div().relative().flex_1().h_full().min_w_0().min_h_0();

            if let Some(ov) = highlight {
                cell = cell.child(div().absolute().inset_0().bg(ov));
            }

            if is_hovered_target {
                cell = cell.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(px(2.5))
                        .border_color(rgba_a(255, 255, 255, 0.72))
                        .bg(rgba_a(255, 255, 255, 0.14)),
                );
            }

            if king_sq_in_check == Some(sq) {
                let glow = check_glow_sprite();
                cell = cell.child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(
                            canvas(
                                |b, _, _| b,
                                move |b, _, window, _cx| {
                                    let _ = window.paint_image(
                                        b,
                                        b,
                                        Corners::default(),
                                        glow.clone(),
                                        0,
                                        false,
                                    );
                                },
                            )
                            .size_full(),
                        ),
                );
            }

            let coord_fg = board_style.coord_color(is_light);
            if show_coords && display_col == 0 {
                cell = cell.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .left(px(5.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(coord_fg)
                        .child(format!("{}", rank_idx + 1)),
                );
            }
            if show_coords && display_row == 7 {
                cell = cell.child(
                    div()
                        .absolute()
                        .bottom(px(3.0))
                        .right(px(5.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(coord_fg)
                        .child(format!("{file}")),
                );
            }

            if let Some((pc, pt)) = piece_here
                && !hidden_by_drag
                && !hidden_by_anim
            {
                cell = cell.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(relative(0.88))
                                .child(ChessPieceIcon::new(pc, pt).piece_style(piece_style)),
                        ),
                );
            }

            if quiet_targets.contains(&sq) {
                let dot_sz = if is_hovered_target { 24.0 } else { 18.0 };
                cell = cell.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(dot_sz))
                                .rounded_full()
                                .bg(rgba_a(20, 22, 26, if is_hovered_target { 0.34 } else { 0.24 })),
                        ),
                );
            } else if capture_targets.contains(&sq) {
                cell = cell.child(
                    div()
                        .absolute()
                        .inset(px(3.0))
                        .rounded_full()
                        .border(px(if is_hovered_target { 5.0 } else { 4.0 }))
                        .border_color(rgba_a(20, 22, 26, if is_hovered_target { 0.42 } else { 0.28 })),
                );
            }

            row_el = row_el.child(cell);
        }
        rows = rows.child(row_el);
    }

    let board_stack = div()
        .relative()
        .size_full()
        .min_w_0()
        .rounded(theme.control_radius(px(3.0)))
        .overflow_hidden()
        .border_1()
        .border_color(
            board_style
                .bezel_trim_color()
                .opacity((0.45 * theme.profile.border_alpha_scale()).clamp(0.15, 0.9)),
        )
        .child(div().absolute().inset_0().child(surface_canvas))
        .child(rows);

    let st_down = state.clone();
    let st_move = state.clone();
    let st_up = state.clone();
    let interactive_board = PointerDrag::new("anthos-chess-board-drag", board_stack)
        .axis(DragAxis::Both)
        .cursor(CursorStyle::Arrow)
        .active_cursor(CursorStyle::ClosedHand)
        .on_drag_start(move |pos, _win, app| {
            st_down.update(app, |st, cx| st.start_board_pointer(pos, cx));
        })
        .on_drag_move(move |frame, _win, app| {
            st_move.update(app, |st, cx| st.move_board_pointer(frame.position, cx));
        })
        .on_drag_end(move |_win, app| {
            st_up.update(app, |st, cx| st.end_board_pointer(cx));
        });

    let mut inner_frame = div()
        .relative()
        .size_full()
        .min_w_0()
        .child(interactive_board);

    if let Some(anim) = active_anim
        && let Some(bb) = s.board_bounds.get()
    {
        let raw_t =
            (anim.started_at.elapsed().as_secs_f32() / (anim.duration_ms as f32 / 1000.0))
                .clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - raw_t).powi(3);
        let sq_w = f32::from(bb.size.width) / 8.0;
        let sq_h = f32::from(bb.size.height) / 8.0;
        let (fc, fr) = square_screen_coords(anim.from, flipped);
        let (tc, tr) = square_screen_coords(anim.to, flipped);
        let cx_px = ((fc as f32 + (tc as f32 - fc as f32) * eased) + 0.5) * sq_w;
        let cy_px = ((fr as f32 + (tr as f32 - fr as f32) * eased) + 0.5) * sq_h;
        let piece_px = (sq_w * 0.88).max(24.0);

        inner_frame = inner_frame.child(
            div()
                .absolute()
                .left(px(cx_px - piece_px * 0.5))
                .top(px(cy_px - piece_px * 0.5))
                .size(px(piece_px))
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _cx| {
                            paint_piece_sprite(bounds, piece_style, anim.color, anim.piece, window);
                        },
                    )
                    .size(px(piece_px)),
                ),
        );
    }

    if let Some(d) = drag
        && d.moved
        && let Some(piece) = board.piece_on(d.from)
        && let Some(pcolor) = board.color_on(d.from)
        && let Some(bb) = s.board_bounds.get()
    {
        let sq_w = f32::from(bb.size.width) / 8.0;
        let piece_px = (sq_w * 1.02).clamp(40.0, 82.0);
        let rel_x = f32::from(d.current.x) - f32::from(bb.origin.x) - piece_px * 0.5;
        let rel_y = f32::from(d.current.y) - f32::from(bb.origin.y) - piece_px * 0.56;
        inner_frame = inner_frame.child(
            div()
                .absolute()
                .left(px(rel_x))
                .top(px(rel_y))
                .size(px(piece_px))
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _cx| {
                            let lifted = Bounds::new(
                                point(bounds.origin.x, bounds.origin.y - px(2.0)),
                                size(bounds.size.width, bounds.size.height),
                            );
                            paint_piece_sprite(lifted, piece_style, pcolor, piece, window);
                        },
                    )
                    .size(px(piece_px)),
                ),
        );
    }

    if let Some(promo) = pending_promo {
        let to_file = promo.to.file() as usize;
        let disp_col = if flipped { 7 - to_file } else { to_file };
        let left_frac = (disp_col as f32) / 8.0;
        let is_top_promo = (promo.to.rank() == Rank::Eighth) ^ flipped;
        let color = side_to_move;

        let st_cancel = state.clone();
        let mut col_box = div()
            .w(px(68.0))
            .p_1p5()
            .rounded(theme.control_radius(theme.radius_md()))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.effective_border())
            .shadow(popover_shadow(theme.ring, theme.profile.shadow_strength()))
            .flex()
            .flex_col()
            .gap_1();

        for piece in [Piece::Queen, Piece::Rook, Piece::Bishop, Piece::Knight] {
            let st_pick = state.clone();
            col_box = col_box.child(
                Pressable::new(("chess-promo", piece as usize))
                    .role(Role::Button)
                    .aria_label(promo_aria_label(piece))
                    .w_full()
                    .h(px(48.0))
                    .rounded(theme.control_radius(theme.radius_sm()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, app| {
                        st_pick.update(app, |st, cx| st.choose_promotion(piece, cx));
                    })
                    .child(
                        ChessPieceIcon::new(color, piece)
                            .piece_style(piece_style)
                            .size(px(40.0)),
                    ),
            );
        }

        let scrim = div()
            .id("chess-promo-scrim")
            .absolute()
            .inset_0()
            .bg(theme.scrim())
            .on_mouse_down(MouseButton::Left, move |_, _, app| {
                st_cancel.update(app, |st, cx| st.cancel_promotion(cx));
            });

        let mut positioned = div().absolute().left(relative(left_frac));
        positioned = if is_top_promo {
            positioned.top(px(6.0))
        } else {
            positioned.bottom(px(6.0))
        };
        let overlay = div()
            .absolute()
            .inset_0()
            .child(scrim)
            .child(positioned.child(col_box));
        inner_frame = inner_frame.child(overlay);
    }

    // Crafted inlaid outer wooden/slate bezel frame around the 1024x1024 board surface
    div()
        .size_full()
        .min_w_0()
        .p(px(10.0))
        .rounded(theme.control_radius(theme.radius_lg()))
        .bg(board_style.bezel_color())
        .border_1()
        .border_color(
            board_style
                .bezel_trim_color()
                .opacity((0.5 * theme.profile.border_alpha_scale()).clamp(0.15, 0.95)),
        )
        .child(inner_frame)
        .into_any_element()
}
