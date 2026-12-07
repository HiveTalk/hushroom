pub mod bot;
pub mod pgn;
pub mod rules;
pub mod session;
pub mod wire;

pub use cozy_chess::{self, BitBoard, Board, Color, File, GameStatus, Move, Piece, Rank, Square};

pub use bot::{compute_best_move, BotSkill};
pub use pgn::{from_pgn, to_pgn, PgnHeaders};
pub use rules::{
    is_insufficient_material, legal_targets_for_square, material_summary, needs_promotion,
    resolve_board_move, LegalTarget, MaterialSummary,
};
pub use session::{
    ChessSession, ClockState, EndReason, MatchOutcome, MoveRecord, TimeControl,
};
pub use wire::{ChessWireMessage, CHESS_WIRE_PREFIX};

#[cfg(test)]
mod tests {
    use super::*;
    use cozy_chess::util::parse_uci_move;

    #[test]
    fn castling_exposes_standard_king_destination_and_executes() {
        let board = Board::from_fen(
            "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R w KQkq - 0 1",
            false,
        )
        .unwrap();
        let targets = legal_targets_for_square(&board, Square::E1);
        assert!(targets.iter().any(|t| t.display_to == Square::G1 && t.is_castle));
        assert!(targets.iter().any(|t| t.display_to == Square::C1 && t.is_castle));

        let mv = resolve_board_move(&board, Square::E1, Square::G1, None).unwrap();
        let mut session = ChessSession::from_fen(&board.to_string(), TimeControl::Untimed).unwrap();
        let rec = session.try_play_move(mv).unwrap();
        assert_eq!(rec.san, "O-O");
        assert_eq!(rec.uci, "e1g1");
        assert_eq!(session.live_board().piece_on(Square::G1), Some(Piece::King));
        assert_eq!(session.live_board().piece_on(Square::F1), Some(Piece::Rook));
    }

    #[test]
    fn en_passant_and_promotion_are_tracked_accurately() {
        let mut session = ChessSession::from_fen(
            "1k6/4P3/8/3pP3/8/8/8/4K3 w - d6 0 1",
            TimeControl::Untimed,
        )
        .unwrap();

        let ep = resolve_board_move(&session.live_board().clone(), Square::E5, Square::D6, None)
            .unwrap();
        let ep_rec = session.try_play_move(ep).unwrap();
        assert_eq!(ep_rec.san, "exd6");
        assert_eq!(ep_rec.captured, Some(Piece::Pawn));
        assert_eq!(session.live_board().piece_on(Square::D5), None);

        // Black king steps to c8, then White promotes on e8 with check (`e8=Q+`).
        let kmv = resolve_board_move(session.live_board(), Square::B8, Square::C8, None).unwrap();
        session.try_play_move(kmv).unwrap();
        assert!(needs_promotion(session.live_board(), Square::E7, Square::E8));
        let promo = resolve_board_move(
            session.live_board(),
            Square::E7,
            Square::E8,
            Some(Piece::Queen),
        )
        .unwrap();
        let promo_rec = session.try_play_move(promo).unwrap();
        assert_eq!(promo_rec.san, "e8=Q+");
        assert!(promo_rec.is_check);
        assert_eq!(session.live_board().piece_on(Square::E8), Some(Piece::Queen));
    }

    #[test]
    fn scholars_mate_and_stalemate_end_session() {
        let mut s = ChessSession::new(TimeControl::Untimed);
        for uci in ["e2e4", "e7e5", "f1c4", "b8c6", "d1h5", "g8f6", "h5f7"] {
            let mv = parse_uci_move(s.live_board(), uci).unwrap();
            s.try_play_move(mv).unwrap();
        }
        assert_eq!(
            s.outcome,
            Some(MatchOutcome {
                winner: Some(Color::White),
                reason: EndReason::Checkmate
            })
        );

        let mut stale = ChessSession::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", TimeControl::Untimed).unwrap();
        assert_eq!(
            stale.outcome,
            Some(MatchOutcome {
                winner: None,
                reason: EndReason::Stalemate
            })
        );
        stale.undo_last();
        assert_eq!(stale.history().len(), 0);
    }

    #[test]
    fn detects_threefold_repetition_and_insufficient_material() {
        let mut s = ChessSession::new(TimeControl::Untimed);
        for uci in [
            "g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8",
        ] {
            let mv = parse_uci_move(s.live_board(), uci).unwrap();
            s.try_play_move(mv).unwrap();
        }
        assert_eq!(
            s.outcome,
            Some(MatchOutcome {
                winner: None,
                reason: EndReason::ThreefoldRepetition
            })
        );

        let kb_kb_same =
            ChessSession::from_fen("8/8/3k4/8/2b5/8/4B3/4K3 w - - 0 1", TimeControl::Untimed)
                .unwrap();
        assert_eq!(
            kb_kb_same.outcome,
            Some(MatchOutcome {
                winner: None,
                reason: EndReason::InsufficientMaterial
            })
        );

        let kb_kb_opp =
            ChessSession::from_fen("8/8/3k4/8/3b4/8/4B3/4K3 w - - 0 1", TimeControl::Untimed)
                .unwrap();
        assert_eq!(kb_kb_opp.outcome, None);
    }

    #[test]
    fn detects_fifty_move_rule_draw() {
        let mut s =
            ChessSession::from_fen("4k3/8/8/8/8/8/3R4/4K3 w - - 99 50", TimeControl::Untimed)
                .unwrap();
        let mv = parse_uci_move(s.live_board(), "d2c2").unwrap();
        s.try_play_move(mv).unwrap();
        assert_eq!(
            s.outcome,
            Some(MatchOutcome {
                winner: None,
                reason: EndReason::FiftyMoveRule
            })
        );
    }

    #[test]
    fn pgn_roundtrip_preserves_headers_and_moves() {
        let mut s = ChessSession::new(TimeControl::Untimed);
        for uci in ["e2e4", "c7c5", "g1f3", "d7d6", "d2d4", "c5d4", "f3d4"] {
            let mv = parse_uci_move(s.live_board(), uci).unwrap();
            s.try_play_move(mv).unwrap();
        }
        let headers = PgnHeaders {
            white: "Alice".into(),
            black: "Bob".into(),
            ..Default::default()
        };
        let pgn = to_pgn(&s, &headers);
        assert!(pgn.contains("1. e4 c5"));
        let (parsed_h, replayed) = from_pgn(&pgn).unwrap();
        assert_eq!(parsed_h.white, "Alice");
        assert_eq!(parsed_h.black, "Bob");
        assert_eq!(replayed.history().len(), 7);
        assert_eq!(replayed.live_board(), s.live_board());
    }

    #[test]
    fn wire_codec_roundtrips_hushroom_room_payload() {
        let msg = ChessWireMessage::MovePlayed {
            game_id: "g-42".into(),
            ply: 1,
            uci: "e2e4".into(),
            white_ms: 180_000,
            black_ms: 180_000,
        };
        let raw = msg.encode_for_room();
        assert!(raw.starts_with(CHESS_WIRE_PREFIX));
        assert_eq!(ChessWireMessage::decode_from_room(&raw), Some(msg));
        assert_eq!(ChessWireMessage::decode_from_room("hello world"), None);
    }

    #[test]
    fn bot_finds_forced_mate_in_one() {
        let board = Board::from_fen("6k1/5ppp/8/8/Q7/8/8/4K3 w - - 0 1", false).unwrap();
        let mv = compute_best_move(&board, BotSkill::Casual).unwrap();
        let mut next = board.clone();
        next.play_unchecked(mv);
        assert_eq!(next.status(), GameStatus::Won);
    }

    #[test]
    fn golden_hushroom_chess_v1_fixtures_roundtrip() {
        #[derive(serde::Deserialize)]
        struct Vector {
            name: String,
            expected_game_id: String,
            encoded: String,
        }

        let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hushroom_chess_v1.json");
        let raw = std::fs::read_to_string(&fixture_path)
            .expect("golden hushroom_chess_v1.json fixture should exist");
        let vectors: Vec<Vector> =
            serde_json::from_str(&raw).expect("valid hushroom_chess_v1.json array");
        assert!(!vectors.is_empty());

        for v in vectors {
            let decoded = ChessWireMessage::decode_from_room(&v.encoded)
                .unwrap_or_else(|| panic!("failed to decode vector `{}`", v.name));
            assert_eq!(decoded.game_id(), v.expected_game_id, "vector `{}`", v.name);
            let reencoded = decoded.encode_for_room();
            assert_eq!(reencoded, v.encoded, "roundtrip mismatch for `{}`", v.name);
        }
    }
}
