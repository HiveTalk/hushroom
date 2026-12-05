use cozy_chess::util::parse_san_move;
use cozy_chess::Color;

use crate::session::{ChessSession, TimeControl};

const STANDARD_START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Standard PGN header block compatible with Nostr NIP-64 (`kind: 64`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgnHeaders {
    pub event: String,
    pub site: String,
    pub date: String,
    pub round: String,
    pub white: String,
    pub black: String,
    pub result: String,
    pub fen: Option<String>,
}

impl Default for PgnHeaders {
    fn default() -> Self {
        Self {
            event: "Hushroom Casual Game".into(),
            site: "Hushroom".into(),
            date: "2026.11.22".into(),
            round: "-".into(),
            white: "White".into(),
            black: "Black".into(),
            result: "*".into(),
            fen: None,
        }
    }
}

/// Formats `session` as a standard Seven Tag Roster PGN string (`NIP-64` ready).
pub fn to_pgn(session: &ChessSession, headers: &PgnHeaders) -> String {
    let result = session
        .outcome
        .map(|o| o.pgn_result().to_string())
        .unwrap_or_else(|| headers.result.clone());

    let mut out = String::new();
    let esc = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
    out.push_str(&format!("[Event \"{}\"]\n", esc(&headers.event)));
    out.push_str(&format!("[Site \"{}\"]\n", esc(&headers.site)));
    out.push_str(&format!("[Date \"{}\"]\n", esc(&headers.date)));
    out.push_str(&format!("[Round \"{}\"]\n", esc(&headers.round)));
    out.push_str(&format!("[White \"{}\"]\n", esc(&headers.white)));
    out.push_str(&format!("[Black \"{}\"]\n", esc(&headers.black)));
    out.push_str(&format!("[Result \"{}\"]\n", esc(&result)));

    if session.initial_fen() != STANDARD_START_FEN {
        out.push_str("[SetUp \"1\"]\n");
        out.push_str(&format!("[FEN \"{}\"]\n", esc(session.initial_fen())));
    }
    out.push('\n');

    let mut line = String::new();
    for rec in session.history() {
        let fullmove = ((rec.ply - 1) / 2) + 1;
        let token = if rec.color == Color::White {
            format!("{fullmove}. {}", rec.san)
        } else if rec.ply == 1 {
            format!("{fullmove}... {}", rec.san)
        } else {
            rec.san.clone()
        };
        if !line.is_empty() && line.len() + 1 + token.len() > 78 {
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&token);
    }
    if !line.is_empty() && line.len() + 1 + result.len() > 78 {
        out.push_str(&line);
        out.push('\n');
        line.clear();
    }
    if !line.is_empty() {
        line.push(' ');
    }
    line.push_str(&result);
    out.push_str(&line);
    out.push('\n');
    out
}

/// Parses a single-game PGN (`NIP-64`) into [`PgnHeaders`] + replayed [`ChessSession`].
pub fn from_pgn(pgn: &str) -> Result<(PgnHeaders, ChessSession), String> {
    let mut headers = PgnHeaders::default();
    let mut movetext = String::new();
    let mut in_headers = true;

    for raw_line in pgn.lines() {
        let trimmed = raw_line.trim();
        if in_headers && trimmed.starts_with('[') && trimmed.ends_with(']') {
            if let Some((k, v)) = parse_tag_pair(trimmed) {
                match k.as_str() {
                    "Event" => headers.event = v,
                    "Site" => headers.site = v,
                    "Date" => headers.date = v,
                    "Round" => headers.round = v,
                    "White" => headers.white = v,
                    "Black" => headers.black = v,
                    "Result" => headers.result = v,
                    "FEN" => headers.fen = Some(v),
                    _ => {}
                }
                continue;
            }
        }
        if !trimmed.is_empty() {
            in_headers = false;
            movetext.push_str(trimmed);
            movetext.push(' ');
        }
    }

    let mut session = match headers.fen.as_deref() {
        Some(fen) => ChessSession::from_fen(fen, TimeControl::Untimed)?,
        None => ChessSession::new(TimeControl::Untimed),
    };

    for tok in strip_pgn_annotations(&movetext).split_whitespace() {
        let tok = tok.trim();
        if tok.is_empty()
            || matches!(tok, "1-0" | "0-1" | "1/2-1/2" | "*")
            || tok.starts_with('$')
            || tok.ends_with('.')
            || tok.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            continue;
        }
        let clean = tok
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
            .trim_end_matches(|c: char| matches!(c, '!' | '?'));
        if clean.is_empty() {
            continue;
        }
        let mv = parse_san_move(session.live_board(), clean)
            .map_err(|_| format!("Invalid PGN move `{tok}`"))?;
        session.try_play_move(mv)?;
    }

    Ok((headers, session))
}

fn parse_tag_pair(line: &str) -> Option<(String, String)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?.trim();
    let space = inner.find(char::is_whitespace)?;
    let key = inner[..space].trim().to_string();
    let val_raw = inner[space..].trim();
    let val = val_raw.strip_prefix('"')?.strip_suffix('"')?;
    Some((key, val.replace("\\\"", "\"").replace("\\\\", "\\")))
}

fn strip_pgn_annotations(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    for ch in raw.chars() {
        match ch {
            '{' if paren_depth == 0 => brace_depth += 1,
            '}' if paren_depth == 0 && brace_depth > 0 => brace_depth -= 1,
            '(' if brace_depth == 0 => paren_depth += 1,
            ')' if brace_depth == 0 && paren_depth > 0 => paren_depth -= 1,
            _ if brace_depth == 0 && paren_depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}
