use cozy_chess::{BitBoard, Board, Color, File, Move, Piece, Rank, Square};

/// Squares on a chessboard matching `a1 = dark`.
const DARK_SQUARES: BitBoard = BitBoard(0xAA55_AA55_AA55_AA55);

/// Legal move projection tuned for board click / drag UI targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegalTarget {
    /// Underlying `cozy-chess` move (uses King-captures-Rook for castling).
    pub mv: Move,
    /// Human-friendly destination square highlighted on the 8x8 board (e.g. `g1`/`c1` for standard castling).
    pub display_to: Square,
    /// True if this target captures an opponent piece (excluding friendly castling rook).
    pub is_capture: bool,
    /// True if this target represents castling.
    pub is_castle: bool,
}

/// Captured piece inventory and net material balance derived from piece counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaterialSummary {
    /// Pieces captured by White (missing Black pieces).
    pub captured_by_white: Vec<Piece>,
    /// Pieces captured by Black (missing White pieces).
    pub captured_by_black: Vec<Piece>,
    /// Positive means White leads in material points (`P=1, N=3, B=3, R=5, Q=9`).
    pub white_advantage: i32,
}

/// Returns true for canonical FIDE dead-position insufficient material cases:
/// `K vs K`, `K+N vs K`, `K+B vs K`, or `K+B vs K+B` with bishops on the same square color.
pub fn is_insufficient_material(board: &Board) -> bool {
    let heavy_or_pawns =
        board.pieces(Piece::Pawn) | board.pieces(Piece::Rook) | board.pieces(Piece::Queen);
    if !heavy_or_pawns.is_empty() {
        return false;
    }
    let knights = board.pieces(Piece::Knight);
    let bishops = board.pieces(Piece::Bishop);
    let minor_count = (knights | bishops).len();
    if minor_count <= 1 {
        return true;
    }
    if minor_count == 2 && knights.is_empty() {
        let white_bishops = board.colored_pieces(Color::White, Piece::Bishop).len();
        let black_bishops = board.colored_pieces(Color::Black, Piece::Bishop).len();
        if white_bishops == 1 && black_bishops == 1 {
            let all_dark = (bishops & DARK_SQUARES) == bishops;
            let all_light = (bishops & !DARK_SQUARES) == bishops;
            return all_dark || all_light;
        }
    }
    false
}

/// Enumerates legal UI targets for a piece on `from`.
pub fn legal_targets_for_square(board: &Board, from: Square) -> Vec<LegalTarget> {
    let side = board.side_to_move();
    if !board.colors(side).has(from) {
        return Vec::new();
    }

    let mut out = Vec::new();
    let ep_sq = board
        .en_passant()
        .map(|f| Square::new(f, Rank::Sixth.relative_to(side)));

    board.generate_moves_for(from.bitboard(), |piece_moves| {
        for mv in piece_moves {
            let is_castle = board.colors(side).has(mv.to);
            let display_to = if is_castle {
                let dest_file = if mv.to.file() > mv.from.file() {
                    File::G
                } else {
                    File::C
                };
                Square::new(dest_file, mv.from.rank())
            } else {
                mv.to
            };
            let is_ep = !is_castle
                && board.piece_on(mv.from) == Some(Piece::Pawn)
                && ep_sq == Some(mv.to)
                && mv.from.file() != mv.to.file()
                && board.piece_on(mv.to).is_none();
            let is_capture = !is_castle && (board.colors(!side).has(mv.to) || is_ep);

            out.push(LegalTarget {
                mv,
                display_to,
                is_capture,
                is_castle,
            });
        }
        false
    });

    out
}

/// Returns true if moving `from -> to` involves a pawn promotion choice.
pub fn needs_promotion(board: &Board, from: Square, to: Square) -> bool {
    let targets = legal_targets_for_square(board, from);
    targets
        .iter()
        .any(|t| (t.display_to == to || t.mv.to == to) && t.mv.promotion.is_some())
}

/// Resolves a board square interaction `(from, to, promotion)` into a legal `cozy_chess::Move`.
/// Accepts standard castling destination squares (`e1 -> g1`) as well as Chess960 rook clicks (`e1 -> h1`).
pub fn resolve_board_move(
    board: &Board,
    from: Square,
    to: Square,
    promotion: Option<Piece>,
) -> Option<Move> {
    let targets = legal_targets_for_square(board, from);
    // Prefer exact display square first so standard castling takes precedence in standard startpos,
    // falling back to rook-target square for Chess960 castling compatibility.
    targets
        .iter()
        .find(|t| t.display_to == to && t.mv.promotion == promotion)
        .or_else(|| {
            targets
                .iter()
                .find(|t| t.mv.to == to && t.mv.promotion == promotion)
        })
        .map(|t| t.mv)
}

/// Summarizes captured material and point advantage relative to a standard starting set.
pub fn material_summary(board: &Board) -> MaterialSummary {
    const START_COUNTS: [(Piece, usize, i32); 5] = [
        (Piece::Queen, 1, 9),
        (Piece::Rook, 2, 5),
        (Piece::Bishop, 2, 3),
        (Piece::Knight, 2, 3),
        (Piece::Pawn, 8, 1),
    ];

    let mut summary = MaterialSummary::default();
    let mut white_pts = 0i32;
    let mut black_pts = 0i32;

    for (piece, start_n, val) in START_COUNTS {
        let w_now = board.colored_pieces(Color::White, piece).len();
        let b_now = board.colored_pieces(Color::Black, piece).len();
        white_pts += (w_now as i32) * val;
        black_pts += (b_now as i32) * val;

        for _ in 0..start_n.saturating_sub(b_now as usize) {
            summary.captured_by_white.push(piece);
        }
        for _ in 0..start_n.saturating_sub(w_now as usize) {
            summary.captured_by_black.push(piece);
        }
    }

    summary.white_advantage = white_pts - black_pts;
    summary
}
