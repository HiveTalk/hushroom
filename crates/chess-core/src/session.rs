use cozy_chess::util::{display_san_move, display_uci_move};
use cozy_chess::{Board, Color, GameStatus, Move, Piece, Rank, Square};
use serde::{Deserialize, Serialize};

use crate::rules::{MaterialSummary, is_insufficient_material, material_summary};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeControl {
    #[default]
    Untimed,
    Fischer {
        initial_secs: u64,
        increment_secs: u64,
    },
}

impl TimeControl {
    pub const PRESETS: [(&'static str, Self); 4] = [
        ("Unlimited", Self::Untimed),
        (
            "1 + 0",
            Self::Fischer {
                initial_secs: 60,
                increment_secs: 0,
            },
        ),
        (
            "3 + 2",
            Self::Fischer {
                initial_secs: 180,
                increment_secs: 2,
            },
        ),
        (
            "10 + 5",
            Self::Fischer {
                initial_secs: 600,
                increment_secs: 5,
            },
        ),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Untimed => "Unlimited",
            Self::Fischer {
                initial_secs: 60,
                increment_secs: 0,
            } => "1 + 0",
            Self::Fischer {
                initial_secs: 180,
                increment_secs: 2,
            } => "3 + 2",
            Self::Fischer {
                initial_secs: 600,
                increment_secs: 5,
            } => "10 + 5",
            Self::Fischer { .. } => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockState {
    pub white_ms: u64,
    pub black_ms: u64,
}

impl ClockState {
    pub fn from_time_control(tc: TimeControl) -> Self {
        match tc {
            TimeControl::Untimed => Self::default(),
            TimeControl::Fischer { initial_secs, .. } => {
                let ms = initial_secs.saturating_mul(1000);
                Self {
                    white_ms: ms,
                    black_ms: ms,
                }
            }
        }
    }

    pub fn format_ms(ms: u64) -> String {
        let total_secs = ms / 1000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        if ms < 10_000 && ms > 0 {
            let tenths = (ms % 1000) / 100;
            format!("{mins}:{secs:02}.{tenths}")
        } else {
            format!("{mins:02}:{secs:02}")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndReason {
    Checkmate,
    Stalemate,
    FiftyMoveRule,
    ThreefoldRepetition,
    InsufficientMaterial,
    Timeout,
    Resignation,
    MutualAgreement,
}

impl EndReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Checkmate => "Checkmate",
            Self::Stalemate => "Stalemate",
            Self::FiftyMoveRule => "Fifty-move rule",
            Self::ThreefoldRepetition => "Threefold repetition",
            Self::InsufficientMaterial => "Insufficient material",
            Self::Timeout => "Time out",
            Self::Resignation => "Resignation",
            Self::MutualAgreement => "Draw agreed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchOutcome {
    pub winner: Option<Color>,
    pub reason: EndReason,
}

impl MatchOutcome {
    pub fn pgn_result(self) -> &'static str {
        match self.winner {
            Some(Color::White) => "1-0",
            Some(Color::Black) => "0-1",
            None => "1/2-1/2",
        }
    }

    pub fn banner_text(self) -> String {
        match self.winner {
            Some(Color::White) => format!("White wins · {}", self.reason.label()),
            Some(Color::Black) => format!("Black wins · {}", self.reason.label()),
            None => format!("Draw · {}", self.reason.label()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveRecord {
    pub ply: usize,
    pub color: Color,
    pub san: String,
    pub uci: String,
    pub from: Square,
    pub to: Square,
    pub display_to: Square,
    pub fen_after: String,
    pub captured: Option<Piece>,
    pub is_check: bool,
}

#[derive(Clone, Debug)]
pub struct ChessSession {
    initial_fen: String,
    boards: Vec<Board>,
    history: Vec<MoveRecord>,
    pub outcome: Option<MatchOutcome>,
    pub draw_offered_by: Option<Color>,
    pub time_control: TimeControl,
    pub clocks: ClockState,
    pub view_ply: Option<usize>,
}

impl Default for ChessSession {
    fn default() -> Self {
        Self::new(TimeControl::Untimed)
    }
}

impl ChessSession {
    pub fn new(time_control: TimeControl) -> Self {
        let board = Board::default();
        Self {
            initial_fen: board.to_string(),
            boards: vec![board],
            history: Vec::new(),
            outcome: None,
            draw_offered_by: None,
            time_control,
            clocks: ClockState::from_time_control(time_control),
            view_ply: None,
        }
    }

    pub fn from_fen(fen: &str, time_control: TimeControl) -> Result<Self, String> {
        let board = Board::from_fen(fen.trim(), false)
            .or_else(|_| Board::from_fen(fen.trim(), true))
            .map_err(|e| format!("Invalid FEN: {e}"))?;
        let mut session = Self {
            initial_fen: board.to_string(),
            boards: vec![board],
            history: Vec::new(),
            outcome: None,
            draw_offered_by: None,
            time_control,
            clocks: ClockState::from_time_control(time_control),
            view_ply: None,
        };
        session.outcome = session.evaluate_terminal_state();
        Ok(session)
    }

    pub fn initial_fen(&self) -> &str {
        &self.initial_fen
    }

    pub fn live_board(&self) -> &Board {
        self.boards.last().expect("boards always has initial state")
    }

    pub fn displayed_ply(&self) -> usize {
        self.view_ply
            .map(|p| p.min(self.history.len()))
            .unwrap_or(self.history.len())
    }

    pub fn displayed_board(&self) -> &Board {
        let idx = self.displayed_ply();
        &self.boards[idx]
    }

    pub fn is_viewing_history(&self) -> bool {
        self.view_ply.is_some_and(|p| p < self.history.len())
    }

    pub fn set_view_ply(&mut self, ply: Option<usize>) {
        self.view_ply = match ply {
            Some(p) if p < self.history.len() => Some(p),
            _ => None,
        };
    }

    pub fn history(&self) -> &[MoveRecord] {
        &self.history
    }

    pub fn side_to_move(&self) -> Color {
        self.live_board().side_to_move()
    }

    pub fn is_finished(&self) -> bool {
        self.outcome.is_some()
    }

    pub fn material(&self) -> MaterialSummary {
        material_summary(self.displayed_board())
    }

    pub fn last_played_squares(&self) -> Option<(Square, Square)> {
        let ply = self.displayed_ply();
        if ply == 0 {
            return None;
        }
        let rec = &self.history[ply - 1];
        Some((rec.from, rec.display_to))
    }

    pub fn try_play_move(&mut self, mv: Move) -> Result<MoveRecord, String> {
        if self.outcome.is_some() {
            return Err("Game has already ended".into());
        }
        let cur = self.live_board().clone();
        if !cur.is_legal(mv) {
            return Err(format!("Illegal move: {mv}"));
        }

        let mover = cur.side_to_move();
        let is_castle = cur.colors(mover).has(mv.to);
        let display_to = if is_castle {
            let df = if mv.to.file() > mv.from.file() {
                cozy_chess::File::G
            } else {
                cozy_chess::File::C
            };
            Square::new(df, mv.from.rank())
        } else {
            mv.to
        };

        let ep_sq = cur
            .en_passant()
            .map(|f| Square::new(f, Rank::Sixth.relative_to(mover)));
        let captured = if is_castle {
            None
        } else if cur.piece_on(mv.from) == Some(Piece::Pawn)
            && ep_sq == Some(mv.to)
            && cur.piece_on(mv.to).is_none()
        {
            Some(Piece::Pawn)
        } else {
            cur.piece_on(mv.to)
        };

        let san = display_san_move(&cur, mv).to_string();
        let uci = display_uci_move(&cur, mv).to_string();

        let mut next_board = cur;
        next_board.play_unchecked(mv);
        let is_check = !next_board.checkers().is_empty();
        let fen_after = next_board.to_string();

        if let TimeControl::Fischer { increment_secs, .. } = self.time_control
            && !self.history.is_empty()
        {
            let inc_ms = increment_secs.saturating_mul(1000);
            match mover {
                Color::White => self.clocks.white_ms = self.clocks.white_ms.saturating_add(inc_ms),
                Color::Black => self.clocks.black_ms = self.clocks.black_ms.saturating_add(inc_ms),
            }
        }

        let rec = MoveRecord {
            ply: self.history.len() + 1,
            color: mover,
            san,
            uci,
            from: mv.from,
            to: mv.to,
            display_to,
            fen_after,
            captured,
            is_check,
        };

        self.boards.push(next_board);
        self.history.push(rec.clone());
        self.view_ply = None;
        if self.draw_offered_by == Some(mover) {
            // Keep pending offer intact only when opponent has not declined; clear stale older offers from other side.
        } else {
            self.draw_offered_by = None;
        }
        self.outcome = self.evaluate_terminal_state();
        Ok(rec)
    }

    pub fn undo_last(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        self.history.pop();
        self.boards.pop();
        self.outcome = None;
        self.draw_offered_by = None;
        self.view_ply = None;
        self.outcome = self.evaluate_terminal_state();
        true
    }

    pub fn undo_plies(&mut self, count: usize) -> usize {
        let mut undone = 0;
        for _ in 0..count {
            if !self.undo_last() {
                break;
            }
            undone += 1;
        }
        undone
    }

    pub fn resign(&mut self, color: Color) {
        if self.outcome.is_none() {
            self.outcome = Some(MatchOutcome {
                winner: Some(!color),
                reason: EndReason::Resignation,
            });
            self.draw_offered_by = None;
        }
    }

    pub fn offer_draw(&mut self, color: Color) {
        if self.outcome.is_none() {
            self.draw_offered_by = Some(color);
        }
    }

    pub fn accept_draw(&mut self) {
        if self.outcome.is_none() && self.draw_offered_by.is_some() {
            self.outcome = Some(MatchOutcome {
                winner: None,
                reason: EndReason::MutualAgreement,
            });
            self.draw_offered_by = None;
        }
    }

    pub fn decline_draw(&mut self) {
        self.draw_offered_by = None;
    }

    /// Advances the active player's clock once at least one move has been played.
    pub fn tick_clock(&mut self, elapsed_ms: u64) {
        if self.outcome.is_some() || self.history.is_empty() {
            return;
        }
        if !matches!(self.time_control, TimeControl::Fischer { .. }) {
            return;
        }
        let stm = self.side_to_move();
        let target = match stm {
            Color::White => &mut self.clocks.white_ms,
            Color::Black => &mut self.clocks.black_ms,
        };
        *target = target.saturating_sub(elapsed_ms);
        if *target == 0 {
            self.outcome = Some(MatchOutcome {
                winner: Some(!stm),
                reason: EndReason::Timeout,
            });
        }
    }

    fn evaluate_terminal_state(&self) -> Option<MatchOutcome> {
        let tip = self.live_board();
        match tip.status() {
            GameStatus::Won => Some(MatchOutcome {
                winner: Some(!tip.side_to_move()),
                reason: EndReason::Checkmate,
            }),
            GameStatus::Drawn => {
                let reason = if tip.generate_moves(|_| true) {
                    EndReason::FiftyMoveRule
                } else {
                    EndReason::Stalemate
                };
                Some(MatchOutcome {
                    winner: None,
                    reason,
                })
            }
            GameStatus::Ongoing => {
                if is_insufficient_material(tip) {
                    return Some(MatchOutcome {
                        winner: None,
                        reason: EndReason::InsufficientMaterial,
                    });
                }
                let prior_matches = self.boards[..self.boards.len() - 1]
                    .iter()
                    .filter(|b| b.same_position(tip))
                    .count();
                if prior_matches >= 2 {
                    return Some(MatchOutcome {
                        winner: None,
                        reason: EndReason::ThreefoldRepetition,
                    });
                }
                None
            }
        }
    }
}
