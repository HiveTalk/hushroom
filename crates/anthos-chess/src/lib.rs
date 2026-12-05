//! Reusable MIT GPUI Chess Board & Hushroom Activity built over `chess-core` (`cozy-chess`).

pub mod activity_view;
pub mod board_texture;
pub mod board_view;
pub mod pieces;
pub mod state;

pub use activity_view::{
    compute_activity_layout, render_chess_activity, ActivityLayoutMetrics, ChessActivityView,
};
pub use chess_core;
pub use pieces::{ChessPieceIcon, PieceStyle};
pub use state::{BoardStyle, ChessActivityState, GameMode, OutgoingChessEvent};
