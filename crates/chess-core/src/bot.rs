use cozy_chess::{Board, Color, Move, Piece, Square};

/// Built-in CPU strength presets running purely off `cozy-chess` without external engines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BotSkill {
    Casual,
    #[default]
    Club,
    Master,
}

impl BotSkill {
    pub const ALL: [Self; 3] = [Self::Casual, Self::Club, Self::Master];

    pub fn label(self) -> &'static str {
        match self {
            Self::Casual => "Casual",
            Self::Club => "Club",
            Self::Master => "Master",
        }
    }

    pub fn depth(self) -> u8 {
        match self {
            Self::Casual => 2,
            Self::Club => 3,
            Self::Master => 4,
        }
    }
}

const INF: i32 = 100_000;
const MATE_SCORE: i32 = 50_000;

/// Computes the strongest legal move for `board` at `depth` using safe pure-Rust Negamax + Alpha-Beta + Quiescence.
pub fn compute_best_move(board: &Board, skill: BotSkill) -> Option<Move> {
    let mut moves = Vec::with_capacity(48);
    board.generate_moves(|pm| {
        for mv in pm {
            moves.push(mv);
        }
        false
    });
    if moves.is_empty() {
        return None;
    }
    order_moves(board, &mut moves);

    let depth = skill.depth();
    let mut best_mv = moves[0];
    let mut best_score = -INF;
    let mut alpha = -INF;
    let beta = INF;

    for mv in moves {
        let mut next = board.clone();
        next.play_unchecked(mv);
        let score = -negamax(&next, depth.saturating_sub(1), -beta, -alpha, 1);
        if score > best_score {
            best_score = score;
            best_mv = mv;
        }
        if score > alpha {
            alpha = score;
        }
    }

    Some(best_mv)
}

fn negamax(board: &Board, depth: u8, mut alpha: i32, beta: i32, ply: i32) -> i32 {
    if board.halfmove_clock() >= 100 || crate::rules::is_insufficient_material(board) {
        return 0;
    }

    let mut moves = Vec::with_capacity(40);
    board.generate_moves(|pm| {
        for mv in pm {
            moves.push(mv);
        }
        false
    });

    if moves.is_empty() {
        return if board.checkers().is_empty() {
            0
        } else {
            -MATE_SCORE + ply
        };
    }

    if depth == 0 {
        return quiesce(board, alpha, beta, 3);
    }

    order_moves(board, &mut moves);

    let mut best = -INF;
    for mv in moves {
        let mut next = board.clone();
        next.play_unchecked(mv);
        let score = -negamax(&next, depth - 1, -beta, -alpha, ply + 1);
        if score > best {
            best = score;
        }
        if score > alpha {
            alpha = score;
        }
        if alpha >= beta {
            break;
        }
    }
    best
}

fn quiesce(board: &Board, mut alpha: i32, beta: i32, depth_left: u8) -> i32 {
    let stand_pat = evaluate_board(board);
    if stand_pat >= beta || depth_left == 0 {
        return stand_pat.min(beta);
    }
    if stand_pat > alpha {
        alpha = stand_pat;
    }

    let stm = board.side_to_move();
    let them = board.colors(!stm);
    let mut captures = Vec::new();
    board.generate_moves(|pm| {
        for mv in pm {
            if them.has(mv.to) || mv.promotion.is_some() {
                captures.push(mv);
            }
        }
        false
    });
    if captures.is_empty() {
        return alpha;
    }
    order_moves(board, &mut captures);

    for mv in captures {
        let mut next = board.clone();
        next.play_unchecked(mv);
        let score = -quiesce(&next, -beta, -alpha, depth_left - 1);
        if score >= beta {
            return beta;
        }
        if score > alpha {
            alpha = score;
        }
    }
    alpha
}

fn order_moves(board: &Board, moves: &mut [Move]) {
    let stm = board.side_to_move();
    let them = board.colors(!stm);
    moves.sort_by_key(|mv| {
        let mut score = 0i32;
        if let Some(victim) = board.piece_on(mv.to)
            && them.has(mv.to)
        {
            let attacker = board.piece_on(mv.from).unwrap_or(Piece::Pawn);
            score += piece_val(victim) * 10 - piece_val(attacker);
        }
        if let Some(promo) = mv.promotion {
            score += piece_val(promo);
        }
        -score
    });
}

fn evaluate_board(board: &Board) -> i32 {
    let stm = board.side_to_move();
    let mut score = 0i32;
    for color in [Color::White, Color::Black] {
        let sign = if color == stm { 1 } else { -1 };
        let mut c_score = 0i32;
        for piece in Piece::ALL {
            let bb = board.colored_pieces(color, piece);
            let base = piece_val(piece);
            for sq in bb {
                c_score += base + pst_bonus(piece, color, sq);
            }
        }
        score += sign * c_score;
    }
    score
}

const fn piece_val(p: Piece) -> i32 {
    match p {
        Piece::Pawn => 100,
        Piece::Knight => 320,
        Piece::Bishop => 330,
        Piece::Rook => 500,
        Piece::Queen => 900,
        Piece::King => 0,
    }
}

fn pst_bonus(piece: Piece, color: Color, sq: Square) -> i32 {
    let rank = match color {
        Color::White => sq.rank() as usize,
        Color::Black => 7 - (sq.rank() as usize),
    };
    let file = sq.file() as usize;
    let idx = rank * 8 + file;
    const PAWN_PST: [i32; 64] = [
        0, 0, 0, 0, 0, 0, 0, 0,
        5, 10, 10, -20, -20, 10, 10, 5,
        5, -5, -10, 0, 0, -10, -5, 5,
        0, 0, 0, 22, 22, 0, 0, 0,
        5, 5, 10, 27, 27, 10, 5, 5,
        10, 10, 20, 32, 32, 20, 10, 10,
        50, 50, 50, 50, 50, 50, 50, 50,
        0, 0, 0, 0, 0, 0, 0, 0,
    ];
    const KNIGHT_PST: [i32; 64] = [
        -50, -40, -30, -30, -30, -30, -40, -50,
        -40, -20, 0, 5, 5, 0, -20, -40,
        -30, 5, 10, 15, 15, 10, 5, -30,
        -30, 0, 15, 20, 20, 15, 0, -30,
        -30, 5, 15, 20, 20, 15, 5, -30,
        -30, 0, 10, 15, 15, 10, 0, -30,
        -40, -20, 0, 0, 0, 0, -20, -40,
        -50, -40, -30, -30, -30, -30, -40, -50,
    ];
    const BISHOP_PST: [i32; 64] = [
        -20, -10, -10, -10, -10, -10, -10, -20,
        -10, 5, 0, 0, 0, 0, 5, -10,
        -10, 10, 10, 10, 10, 10, 10, -10,
        -10, 0, 10, 10, 10, 10, 0, -10,
        -10, 5, 5, 10, 10, 5, 5, -10,
        -10, 0, 5, 10, 10, 5, 0, -10,
        -10, 0, 0, 0, 0, 0, 0, -10,
        -20, -10, -10, -10, -10, -10, -10, -20,
    ];
    const ROOK_PST: [i32; 64] = [
        0, 0, 0, 5, 5, 0, 0, 0,
        -5, 0, 0, 0, 0, 0, 0, -5,
        -5, 0, 0, 0, 0, 0, 0, -5,
        -5, 0, 0, 0, 0, 0, 0, -5,
        -5, 0, 0, 0, 0, 0, 0, -5,
        -5, 0, 0, 0, 0, 0, 0, -5,
        5, 10, 10, 10, 10, 10, 10, 5,
        0, 0, 0, 0, 0, 0, 0, 0,
    ];
    const QUEEN_PST: [i32; 64] = [
        -20, -10, -10, -5, -5, -10, -10, -20,
        -10, 0, 5, 0, 0, 0, 0, -10,
        -10, 5, 5, 5, 5, 5, 0, -10,
        0, 0, 5, 5, 5, 5, 0, -5,
        -5, 0, 5, 5, 5, 5, 0, -5,
        -10, 0, 5, 5, 5, 5, 0, -10,
        -10, 0, 0, 0, 0, 0, 0, -10,
        -20, -10, -10, -5, -5, -10, -10, -20,
    ];
    const KING_PST: [i32; 64] = [
        20, 30, 10, 0, 0, 10, 30, 20,
        20, 20, 0, 0, 0, 0, 20, 20,
        -10, -20, -20, -20, -20, -20, -20, -10,
        -20, -30, -30, -40, -40, -30, -30, -20,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
    ];

    match piece {
        Piece::Pawn => PAWN_PST[idx],
        Piece::Knight => KNIGHT_PST[idx],
        Piece::Bishop => BISHOP_PST[idx],
        Piece::Rook => ROOK_PST[idx],
        Piece::Queen => QUEEN_PST[idx],
        Piece::King => KING_PST[idx],
    }
}
