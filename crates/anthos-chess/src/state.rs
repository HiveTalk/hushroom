use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anthos_scroll::SmoothScrollState;
use anthos_ui::{toast_error, toast_info, toast_success};
use chess_core::{
    compute_best_move, cozy_chess::util::parse_uci_move, from_pgn, legal_targets_for_square,
    needs_promotion, resolve_board_move, to_pgn, BotSkill, ChessSession, ChessWireMessage, Color,
    Move, PgnHeaders, Piece, Square, TimeControl,
};
use gpui::{App, AppContext, Bounds, ClipboardItem, Context, Entity, Pixels, Point, Task};

pub use crate::board_texture::BoardStyle;
pub use crate::pieces::PieceStyle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GameMode {
    #[default]
    VsBot,
    PassAndPlay,
    HushroomRoom,
}

impl GameMode {
    pub const ALL: [Self; 3] = [Self::VsBot, Self::PassAndPlay, Self::HushroomRoom];

    pub fn label(self) -> &'static str {
        match self {
            Self::VsBot => "vs CPU",
            Self::PassAndPlay => "Local 2P",
            Self::HushroomRoom => "Hushroom Room",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DragState {
    pub from: Square,
    pub start: Point<Pixels>,
    pub current: Point<Pixels>,
    pub moved: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PendingPromotion {
    pub from: Square,
    pub to: Square,
}

#[derive(Clone, Copy, Debug)]
pub struct MoveAnim {
    pub from: Square,
    pub to: Square,
    pub color: Color,
    pub piece: Piece,
    pub started_at: Instant,
    pub duration_ms: u64,
}

#[derive(Clone, Debug)]
pub struct OutgoingChessEvent {
    pub wire: ChessWireMessage,
    pub pgn: String,
    pub alt: String,
}

pub type WireSendCallback = Arc<dyn Fn(OutgoingChessEvent, &mut App) + 'static>;

/// Complete state & async orchestration entity for the standalone or embedded Hushroom `'chess'` Activity.
pub struct ChessActivityState {
    pub game_id: String,
    pub session: ChessSession,
    pub mode: GameMode,
    pub local_color: Color,
    pub bot_skill: BotSkill,
    pub board_style: BoardStyle,
    pub piece_style: PieceStyle,
    pub flipped: bool,
    pub selected: Option<Square>,
    pub drag: Option<DragState>,
    pub hover_sq: Option<Square>,
    pub pending_promotion: Option<PendingPromotion>,
    pub last_anim: Option<MoveAnim>,
    pub bot_thinking: bool,
    pub show_coords: bool,
    pub white_name: String,
    pub black_name: String,
    pub board_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub move_scroll: Entity<SmoothScrollState>,
    pub activity_scroll: Entity<SmoothScrollState>,
    game_seq: u64,
    wire_sender: Option<WireSendCallback>,
    _bot_task: Option<Task<()>>,
    _anim_task: Option<Task<()>>,
    _clock_task: Task<()>,
}

impl ChessActivityState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let move_scroll = cx.new(|_| SmoothScrollState::new());
        let activity_scroll = cx.new(|_| SmoothScrollState::new());
        let entity_weak = cx.weak_entity();
        let clock_task = cx.spawn(async move |_, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let now = Instant::now();
                let dt = now.duration_since(last).as_millis().clamp(1, 250) as u64;
                last = now;
                let alive = entity_weak.update(cx, |state, cx| {
                    if matches!(state.session.time_control, TimeControl::Fischer { .. })
                        && !state.session.history().is_empty()
                        && !state.session.is_finished()
                    {
                        state.session.tick_clock(dt);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        Self {
            game_id: "chess-local".into(),
            session: ChessSession::new(TimeControl::PRESETS[2].1),
            mode: GameMode::VsBot,
            local_color: Color::White,
            bot_skill: BotSkill::Club,
            board_style: BoardStyle::Walnut,
            piece_style: PieceStyle::Sculpted,
            flipped: false,
            selected: None,
            drag: None,
            hover_sq: None,
            pending_promotion: None,
            last_anim: None,
            bot_thinking: false,
            show_coords: true,
            white_name: "You".into(),
            black_name: "Anthos CPU (Club)".into(),
            board_bounds: Rc::new(Cell::new(None)),
            move_scroll,
            activity_scroll,
            game_seq: 1,
            wire_sender: None,
            _bot_task: None,
            _anim_task: None,
            _clock_task: clock_task,
        }
    }

    pub fn set_wire_sender(&mut self, sender: Option<WireSendCallback>) {
        self.wire_sender = sender;
    }

    pub fn can_interact_with_side(&self, side: Color) -> bool {
        if self.session.is_finished()
            || self.session.is_viewing_history()
            || self.bot_thinking
            || self.pending_promotion.is_some()
        {
            return false;
        }
        match self.mode {
            GameMode::PassAndPlay => true,
            GameMode::VsBot | GameMode::HushroomRoom => side == self.local_color,
        }
    }

    pub fn set_mode(&mut self, mode: GameMode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.reset_game(cx);
    }

    pub fn set_bot_skill(&mut self, skill: BotSkill, cx: &mut Context<Self>) {
        self.bot_skill = skill;
        self.sync_player_labels();
        cx.notify();
    }

    pub fn set_time_control(&mut self, tc: TimeControl, cx: &mut Context<Self>) {
        self.session.time_control = tc;
        self.reset_game(cx);
    }

    pub fn reset_game(&mut self, cx: &mut Context<Self>) {
        let tc = self.session.time_control;
        self.game_seq = self.game_seq.wrapping_add(1);
        self.session = ChessSession::new(tc);
        self.selected = None;
        self.drag = None;
        self.hover_sq = None;
        self.pending_promotion = None;
        self.last_anim = None;
        self.bot_thinking = false;
        self._bot_task = None;
        self._anim_task = None;
        self.flipped = match self.mode {
            GameMode::VsBot | GameMode::HushroomRoom => self.local_color == Color::Black,
            GameMode::PassAndPlay => false,
        };
        self.sync_player_labels();
        if self.mode == GameMode::HushroomRoom {
            self.emit_wire(
                ChessWireMessage::Invite {
                    game_id: self.game_id.clone(),
                    host_color: self.local_color,
                    time_control: self.session.time_control,
                    initial_fen: self.session.initial_fen().to_string(),
                },
                cx,
            );
        }
        self.trigger_bot_if_needed(cx);
        cx.notify();
    }

    pub fn swap_sides(&mut self, cx: &mut Context<Self>) {
        self.local_color = !self.local_color;
        self.flipped = self.local_color == Color::Black;
        self.reset_game(cx);
    }

    pub fn flip_board(&mut self, cx: &mut Context<Self>) {
        self.flipped = !self.flipped;
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.mode == GameMode::HushroomRoom {
            return;
        }
        self.game_seq = self.game_seq.wrapping_add(1);
        self.bot_thinking = false;
        self._bot_task = None;
        self.selected = None;
        self.drag = None;
        self.hover_sq = None;
        self.pending_promotion = None;
        self.last_anim = None;

        let count = if self.mode == GameMode::VsBot && self.session.side_to_move() == self.local_color
        {
            2
        } else {
            1
        };
        self.session.undo_plies(count);
        self.trigger_bot_if_needed(cx);
        cx.notify();
    }

    pub fn offer_or_accept_draw(&mut self, cx: &mut Context<Self>) {
        if self.session.is_finished() {
            return;
        }
        let actor = match self.mode {
            GameMode::PassAndPlay => self.session.side_to_move(),
            GameMode::VsBot | GameMode::HushroomRoom => self.local_color,
        };
        if let Some(offerer) = self.session.draw_offered_by
            && offerer != actor
        {
            self.session.accept_draw();
            if self.mode == GameMode::HushroomRoom {
                self.emit_wire(
                    ChessWireMessage::AcceptDraw {
                        game_id: self.game_id.clone(),
                    },
                    cx,
                );
            }
        } else {
            self.session.offer_draw(actor);
            if self.mode == GameMode::HushroomRoom {
                self.emit_wire(
                    ChessWireMessage::OfferDraw {
                        game_id: self.game_id.clone(),
                        by: actor,
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn resign(&mut self, cx: &mut Context<Self>) {
        if self.session.is_finished() {
            return;
        }
        let actor = match self.mode {
            GameMode::PassAndPlay => self.session.side_to_move(),
            GameMode::VsBot | GameMode::HushroomRoom => self.local_color,
        };
        self.session.resign(actor);
        if self.mode == GameMode::HushroomRoom {
            self.emit_wire(
                ChessWireMessage::Resign {
                    game_id: self.game_id.clone(),
                    by: actor,
                },
                cx,
            );
        }
        cx.notify();
    }

    pub fn current_fen(&self) -> String {
        self.session.displayed_board().to_string()
    }

    pub fn current_pgn(&self) -> String {
        to_pgn(
            &self.session,
            &PgnHeaders {
                event: "Hushroom Chess Activity".into(),
                site: "Cordn MLS (NIP-64)".into(),
                white: self.white_name.clone(),
                black: self.black_name.clone(),
                ..Default::default()
            },
        )
    }

    pub fn share_nip64_entity(entity: &Entity<Self>, app: &mut App) {
        let (wire_sender, event) = {
            let s = entity.read(app);
            let pgn = s.current_pgn();
            let wire = ChessWireMessage::SyncPgn {
                game_id: s.game_id.clone(),
                pgn: pgn.clone(),
            };
            let alt = s.describe_wire_alt(&wire);
            (
                s.wire_sender.clone(),
                OutgoingChessEvent { wire, pgn, alt },
            )
        };
        if let Some(cb) = wire_sender {
            app.defer(move |app| cb(event, app));
        }
    }

    pub fn describe_wire_alt(&self, msg: &ChessWireMessage) -> String {
        let result = self
            .session
            .outcome
            .map(|o| o.pgn_result())
            .unwrap_or("*");
        match msg {
            ChessWireMessage::Invite { time_control, .. } => format!(
                "Chess challenge ({}) · {} vs {}",
                time_control.label(),
                self.white_name,
                self.black_name
            ),
            ChessWireMessage::MovePlayed { ply, .. } => {
                let san = self
                    .session
                    .history()
                    .last()
                    .map(|r| r.san.as_str())
                    .unwrap_or("?");
                let move_no = (ply + 1) / 2;
                let prefix = if ply % 2 == 1 {
                    format!("{move_no}. {san}")
                } else {
                    format!("{move_no}... {san}")
                };
                if let Some(out) = self.session.outcome {
                    format!("Chess · {prefix} — {}", out.banner_text())
                } else {
                    format!("Chess · {prefix} ({result})")
                }
            }
            ChessWireMessage::OfferDraw { .. } => "Chess · Draw offered".into(),
            ChessWireMessage::AcceptDraw { .. } => "Chess · Draw agreed (1/2-1/2)".into(),
            ChessWireMessage::DeclineDraw { .. } => "Chess · Draw declined".into(),
            ChessWireMessage::Resign { by, .. } => {
                format!("Chess · {:?} resigned ({result})", by)
            }
            ChessWireMessage::SyncPgn { .. } => format!(
                "Chess · {} vs {} ({} moves, {result})",
                self.white_name,
                self.black_name,
                self.session.history().len().div_ceil(2)
            ),
        }
    }

    /// Applies an incoming NIP-64 (`kind: 64`) PGN + optional `hushroom-chess` sync payload into this board.
    pub fn apply_nip64_envelope(
        &mut self,
        pgn: &str,
        wire: Option<ChessWireMessage>,
        peer_name: &str,
        local_name: &str,
        cx: &mut Context<Self>,
    ) {
        let local_label = if local_name.trim().is_empty() {
            "You"
        } else {
            local_name.trim()
        };
        let peer_label = if peer_name.trim().is_empty() {
            "Opponent"
        } else {
            peer_name.trim()
        };

        match wire {
            Some(ChessWireMessage::Invite {
                game_id,
                host_color,
                time_control,
                initial_fen,
            }) => {
                let loaded = ChessSession::from_fen(&initial_fen, time_control)
                    .or_else(|_| from_pgn(pgn).map(|(_, s)| s));
                if let Ok(sess) = loaded {
                    self.game_seq = self.game_seq.wrapping_add(1);
                    self.game_id = game_id;
                    self.mode = GameMode::HushroomRoom;
                    self.local_color = !host_color;
                    self.flipped = self.local_color == Color::Black;
                    self.session = sess;
                    self.selected = None;
                    self.drag = None;
                    self.hover_sq = None;
                    self.pending_promotion = None;
                    self.last_anim = None;
                    self.bot_thinking = false;
                    self._bot_task = None;
                    if self.local_color == Color::White {
                        self.white_name = local_label.to_owned();
                        self.black_name = peer_label.to_owned();
                    } else {
                        self.white_name = peer_label.to_owned();
                        self.black_name = local_label.to_owned();
                    }
                    cx.notify();
                }
            }
            Some(msg) => {
                let msg_gid = msg.game_id().to_owned();
                let incremental = self.game_id == msg_gid
                    && match &msg {
                        ChessWireMessage::MovePlayed { ply, .. } => {
                            *ply == self.session.history().len() + 1
                        }
                        ChessWireMessage::SyncPgn { .. } => false,
                        _ => true,
                    };
                if incremental {
                    self.apply_wire_message(msg, cx);
                } else if !pgn.trim().is_empty()
                    && let Ok((headers, mut sess)) = from_pgn(pgn)
                {
                    if let ChessWireMessage::MovePlayed {
                        white_ms,
                        black_ms,
                        ..
                    } = msg
                        && (white_ms > 0 || black_ms > 0)
                    {
                        sess.clocks.white_ms = white_ms;
                        sess.clocks.black_ms = black_ms;
                    }
                    self.game_seq = self.game_seq.wrapping_add(1);
                    self.game_id = msg_gid;
                    self.mode = GameMode::HushroomRoom;
                    self.session = sess;
                    if !headers.white.trim().is_empty() {
                        self.white_name = headers.white;
                    }
                    if !headers.black.trim().is_empty() {
                        self.black_name = headers.black;
                    }
                    self.selected = None;
                    self.drag = None;
                    self.hover_sq = None;
                    self.pending_promotion = None;
                    self.last_anim = None;
                    self.bot_thinking = false;
                    self._bot_task = None;
                    cx.notify();
                } else {
                    self.apply_wire_message(msg, cx);
                }
            }
            None => {
                self.import_pgn(pgn, cx);
            }
        }
    }

    pub fn copy_fen(entity: &Entity<Self>, app: &mut App) {
        let fen = entity.read(app).current_fen();
        app.write_to_clipboard(ClipboardItem::new_string(fen.clone()));
        toast_info("Copied FEN", Some(fen), app);
    }

    pub fn copy_pgn(entity: &Entity<Self>, app: &mut App) {
        let pgn = entity.read(app).current_pgn();
        app.write_to_clipboard(ClipboardItem::new_string(pgn));
        toast_success("Copied PGN (NIP-64 ready)", None::<&str>, app);
    }

    pub fn import_pgn(&mut self, pgn: &str, cx: &mut Context<Self>) {
        match from_pgn(pgn) {
            Ok((headers, sess)) => {
                self.game_seq = self.game_seq.wrapping_add(1);
                self.session = sess;
                self.white_name = headers.white;
                self.black_name = headers.black;
                self.selected = None;
                self.drag = None;
                self.hover_sq = None;
                self.pending_promotion = None;
                self.last_anim = None;
                self.bot_thinking = false;
                cx.notify();
            }
            Err(err) => {
                toast_error("Invalid PGN", Some(err), cx);
            }
        }
    }

    /// Applies an incoming message from a Hushroom DM/channel into this board cleanly.
    pub fn apply_wire_message(&mut self, msg: ChessWireMessage, cx: &mut Context<Self>) {
        if msg.game_id() != self.game_id {
            return;
        }
        match msg {
            ChessWireMessage::Invite {
                host_color,
                time_control,
                initial_fen,
                ..
            } => {
                if let Ok(sess) = ChessSession::from_fen(&initial_fen, time_control) {
                    self.game_seq = self.game_seq.wrapping_add(1);
                    self.mode = GameMode::HushroomRoom;
                    self.local_color = !host_color;
                    self.flipped = self.local_color == Color::Black;
                    self.session = sess;
                    self.selected = None;
                    self.drag = None;
                    self.hover_sq = None;
                    self.pending_promotion = None;
                    self.last_anim = None;
                    self.sync_player_labels();
                    cx.notify();
                }
            }
            ChessWireMessage::MovePlayed {
                ply,
                uci,
                white_ms,
                black_ms,
                ..
            } => {
                if ply == self.session.history().len() + 1
                    && let Ok(mv) = parse_uci_move(self.session.live_board(), &uci)
                    && let Ok(rec) = self.session.try_play_move(mv)
                {
                    self.session.clocks.white_ms = white_ms;
                    self.session.clocks.black_ms = black_ms;
                    self.selected = None;
                    self.drag = None;
                    self.hover_sq = None;
                    if let Some(piece) = self.session.live_board().piece_on(rec.display_to) {
                        self.start_move_anim(rec.from, rec.display_to, rec.color, piece, cx);
                    }
                    cx.notify();
                }
            }
            ChessWireMessage::OfferDraw { by, .. } => {
                self.session.offer_draw(by);
                cx.notify();
            }
            ChessWireMessage::AcceptDraw { .. } => {
                self.session.accept_draw();
                cx.notify();
            }
            ChessWireMessage::DeclineDraw { .. } => {
                self.session.decline_draw();
                cx.notify();
            }
            ChessWireMessage::Resign { by, .. } => {
                self.session.resign(by);
                cx.notify();
            }
            ChessWireMessage::SyncPgn { pgn, .. } => {
                self.import_pgn(&pgn, cx);
            }
        }
    }

    pub fn point_to_square(&self, pt: Point<Pixels>) -> Option<Square> {
        let b = self.board_bounds.get()?;
        let w = f32::from(b.size.width).max(1.0);
        let h = f32::from(b.size.height).max(1.0);
        let rx = f32::from(pt.x) - f32::from(b.origin.x);
        let ry = f32::from(pt.y) - f32::from(b.origin.y);
        if rx < 0.0 || ry < 0.0 || rx >= w || ry >= h {
            return None;
        }
        let col = ((rx / w) * 8.0).floor().clamp(0.0, 7.0) as usize;
        let row = ((ry / h) * 8.0).floor().clamp(0.0, 7.0) as usize;
        let file_idx = if self.flipped { 7 - col } else { col };
        let rank_idx = if self.flipped { row } else { 7 - row };
        Some(Square::new(
            chess_core::File::ALL[file_idx],
            chess_core::Rank::ALL[rank_idx],
        ))
    }

    pub fn start_board_pointer(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(sq) = self.point_to_square(pos) else {
            return;
        };
        let stm = self.session.side_to_move();
        if !self.can_interact_with_side(stm) {
            return;
        }

        if let Some(sel) = self.selected
            && sel != sq
        {
            let targets = legal_targets_for_square(self.session.live_board(), sel);
            if targets
                .iter()
                .any(|t| t.display_to == sq || t.mv.to == sq)
            {
                self.attempt_user_move(sel, sq, true, cx);
                return;
            }
        }

        let board = self.session.live_board();
        if board.color_on(sq) == Some(stm) {
            self.drag = Some(DragState {
                from: sq,
                start: pos,
                current: pos,
                moved: false,
            });
            self.hover_sq = Some(sq);
            cx.notify();
        } else {
            self.selected = None;
            self.hover_sq = None;
            cx.notify();
        }
    }

    pub fn move_board_pointer(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let hovered = self.point_to_square(pos);
        if let Some(drag) = &mut self.drag {
            let dx = f32::from(pos.x) - f32::from(drag.start.x);
            let dy = f32::from(pos.y) - f32::from(drag.start.y);
            if (dx * dx + dy * dy).sqrt() >= 5.0 {
                drag.moved = true;
            }
            drag.current = pos;
            self.hover_sq = hovered;
            cx.notify();
        }
    }

    pub fn end_board_pointer(&mut self, cx: &mut Context<Self>) {
        self.hover_sq = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.moved {
            if let Some(drop_sq) = self.point_to_square(drag.current) {
                if drop_sq == drag.from {
                    self.selected = Some(drag.from);
                } else {
                    let valid = legal_targets_for_square(self.session.live_board(), drag.from)
                        .iter()
                        .any(|t| t.display_to == drop_sq || t.mv.to == drop_sq);
                    if valid {
                        self.attempt_user_move(drag.from, drop_sq, false, cx);
                        return;
                    }
                    self.selected = None;
                }
            } else {
                self.selected = None;
            }
        } else {
            self.selected = if self.selected == Some(drag.from) {
                None
            } else {
                Some(drag.from)
            };
        }
        cx.notify();
    }

    pub fn choose_promotion(&mut self, piece: Piece, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_promotion.take() else {
            return;
        };
        if let Some(mv) =
            resolve_board_move(self.session.live_board(), pending.from, pending.to, Some(piece))
        {
            self.commit_local_move(mv, false, cx);
        }
        cx.notify();
    }

    pub fn cancel_promotion(&mut self, cx: &mut Context<Self>) {
        self.pending_promotion = None;
        self.selected = None;
        cx.notify();
    }

    fn attempt_user_move(
        &mut self,
        from: Square,
        to: Square,
        animate: bool,
        cx: &mut Context<Self>,
    ) {
        let board = self.session.live_board();
        if needs_promotion(board, from, to) {
            self.pending_promotion = Some(PendingPromotion { from, to });
            self.selected = None;
            cx.notify();
            return;
        }
        if let Some(mv) = resolve_board_move(board, from, to, None) {
            self.commit_local_move(mv, animate, cx);
        } else {
            self.selected = None;
            cx.notify();
        }
    }

    fn commit_local_move(&mut self, mv: Move, animate: bool, cx: &mut Context<Self>) {
        if let Ok(rec) = self.session.try_play_move(mv) {
            self.selected = None;
            self.drag = None;
            self.hover_sq = None;
            self.pending_promotion = None;
            if animate
                && let Some(piece) = self.session.live_board().piece_on(rec.display_to)
            {
                self.start_move_anim(rec.from, rec.display_to, rec.color, piece, cx);
            }
            if self.mode == GameMode::HushroomRoom {
                self.emit_wire(
                    ChessWireMessage::MovePlayed {
                        game_id: self.game_id.clone(),
                        ply: rec.ply,
                        uci: rec.uci,
                        white_ms: self.session.clocks.white_ms,
                        black_ms: self.session.clocks.black_ms,
                    },
                    cx,
                );
            }
            self.trigger_bot_if_needed(cx);
        } else {
            self.selected = None;
        }
        cx.notify();
    }

    fn start_move_anim(
        &mut self,
        from: Square,
        to: Square,
        color: Color,
        piece: Piece,
        cx: &mut Context<Self>,
    ) {
        self.last_anim = Some(MoveAnim {
            from,
            to,
            color,
            piece,
            started_at: Instant::now(),
            duration_ms: 140,
        });
        let entity_weak = cx.weak_entity();
        self._anim_task = Some(cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = entity_weak
                    .update(cx, |st, cx| {
                        let done = st.last_anim.is_none_or(|a| {
                            a.started_at.elapsed().as_millis() as u64 >= a.duration_ms
                        });
                        if done {
                            st.last_anim = None;
                            cx.notify();
                            false
                        } else {
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn trigger_bot_if_needed(&mut self, cx: &mut Context<Self>) {
        if self.mode != GameMode::VsBot || self.session.is_finished() {
            return;
        }
        let stm = self.session.side_to_move();
        if stm == self.local_color {
            return;
        }
        self.bot_thinking = true;
        let board = self.session.live_board().clone();
        let skill = self.bot_skill;
        let seq = self.game_seq;

        self._bot_task = Some(cx.spawn(async move |this, cx| {
            let best = cx
                .background_executor()
                .spawn(async move {
                    std::thread::sleep(Duration::from_millis(160));
                    compute_best_move(&board, skill)
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                if state.game_seq != seq || state.mode != GameMode::VsBot {
                    return;
                }
                state.bot_thinking = false;
                if let Some(mv) = best
                    && let Ok(rec) = state.session.try_play_move(mv)
                    && let Some(piece) = state.session.live_board().piece_on(rec.display_to)
                {
                    state.start_move_anim(rec.from, rec.display_to, rec.color, piece, cx);
                }
                cx.notify();
            });
        }));
    }

    fn emit_wire(&self, wire: ChessWireMessage, cx: &mut App) {
        if let Some(cb) = self.wire_sender.as_ref().map(Arc::clone) {
            let event = OutgoingChessEvent {
                pgn: self.current_pgn(),
                alt: self.describe_wire_alt(&wire),
                wire,
            };
            // Defer emission until the current Entity<Self> lease drops so store
            // updates triggered by outgoing wire events can safely read ChessActivityState.
            cx.defer(move |app| cb(event, app));
        }
    }

    fn sync_player_labels(&mut self) {
        match self.mode {
            GameMode::VsBot => {
                let cpu = format!("Anthos CPU ({})", self.bot_skill.label());
                if self.local_color == Color::White {
                    self.white_name = "You".into();
                    self.black_name = cpu;
                } else {
                    self.white_name = cpu;
                    self.black_name = "You".into();
                }
            }
            GameMode::PassAndPlay => {
                self.white_name = "White".into();
                self.black_name = "Black".into();
            }
            GameMode::HushroomRoom => {
                if self.local_color == Color::White {
                    self.white_name = "You (White)".into();
                    self.black_name = "Opponent".into();
                } else {
                    self.white_name = "Opponent".into();
                    self.black_name = "You (Black)".into();
                }
            }
        }
    }
}
