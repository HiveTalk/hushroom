use cozy_chess::Color;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::session::TimeControl;

/// Structured prefix carried in Hushroom / Cordn MLS / Nostr E2EE chat messages for interactive Chess sync.
/// Until 2026-12-06 it was `umbra-chess:v1:`, the name of the app this format
/// comes from. A build from before that, Hushroom 0.0.5 included, neither
/// reads this one nor is read.
pub const CHESS_WIRE_PREFIX: &str = "hushroom-chess:v1:";

mod color_serde {
    use super::*;

    pub fn serialize<S: Serializer>(color: &Color, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match color {
            Color::White => "w",
            Color::Black => "b",
        })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Color, D::Error> {
        let s = String::deserialize(deserializer)?;
        match s.as_str() {
            "w" | "white" | "White" => Ok(Color::White),
            "b" | "black" | "Black" => Ok(Color::Black),
            _ => Err(serde::de::Error::custom("expected chess color `w` or `b`")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChessWireMessage {
    Invite {
        game_id: String,
        #[serde(with = "color_serde")]
        host_color: Color,
        time_control: TimeControl,
        initial_fen: String,
    },
    MovePlayed {
        game_id: String,
        ply: usize,
        uci: String,
        white_ms: u64,
        black_ms: u64,
    },
    OfferDraw {
        game_id: String,
        #[serde(with = "color_serde")]
        by: Color,
    },
    AcceptDraw {
        game_id: String,
    },
    DeclineDraw {
        game_id: String,
    },
    Resign {
        game_id: String,
        #[serde(with = "color_serde")]
        by: Color,
    },
    SyncPgn {
        game_id: String,
        pgn: String,
    },
}

impl ChessWireMessage {
    pub fn game_id(&self) -> &str {
        match self {
            Self::Invite { game_id, .. }
            | Self::MovePlayed { game_id, .. }
            | Self::OfferDraw { game_id, .. }
            | Self::AcceptDraw { game_id }
            | Self::DeclineDraw { game_id }
            | Self::Resign { game_id, .. }
            | Self::SyncPgn { game_id, .. } => game_id,
        }
    }

    pub fn encode_for_room(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{CHESS_WIRE_PREFIX}{json}")
    }

    pub fn decode_from_room(raw: &str) -> Option<Self> {
        let payload = raw.trim().strip_prefix(CHESS_WIRE_PREFIX)?;
        serde_json::from_str(payload).ok()
    }
}
