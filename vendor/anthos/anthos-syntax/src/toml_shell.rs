// ---------------------------------------------------------------------------
// TOML (`Cargo.toml`) & Shell (`cargo ...`) Scanners
// ---------------------------------------------------------------------------

use std::ops::Range;

use crate::rust_lexer::{is_ident_continue, is_ident_start, peek_char_at, scan_quoted_string};
use crate::TokenKind;

pub(crate) fn tokenize_toml(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let mut line_start = 0usize;

    for line in s.split_inclusive('\n') {
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        let ws_pad = line.len() - trimmed.len();
        let base = line_start + ws_pad;

        if trimmed.starts_with('#') {
            let end = line.trim_end_matches(['\r', '\n']).len() + line_start;
            out.push((base..end, TokenKind::Comment));
        } else if trimmed.starts_with('[') {
            if let Some(close) = trimmed.find(']') {
                out.push((base..base + close + 1, TokenKind::Type));
            }
        } else if let Some(eq_rel) = trimmed.find('=') {
            let key_part = trimmed[..eq_rel].trim_end();
            if !key_part.is_empty() {
                out.push((base..base + key_part.len(), TokenKind::Property));
            }
            let eq_abs = base + eq_rel;
            out.push((eq_abs..eq_abs + 1, TokenKind::Operator));
            tokenize_toml_rhs(s, eq_abs + 1, line_end, &mut out);
        }

        line_start = line_end;
    }
    out
}

fn tokenize_toml_rhs(
    s: &str,
    mut i: usize,
    end: usize,
    out: &mut Vec<(Range<usize>, TokenKind)>,
) {
    while i < end {
        let ch = match peek_char_at(s, i) {
            Some(c) => c,
            None => break,
        };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '#' {
            let trimmed_end = s[i..end].trim_end_matches(['\r', '\n']).len() + i;
            out.push((i..trimmed_end, TokenKind::Comment));
            break;
        }
        if ch == '"' {
            let str_end = scan_quoted_string(s, i).min(end);
            out.push((i..str_end, TokenKind::String));
            i = str_end;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut cur = i + 1;
            while cur < end
                && peek_char_at(s, cur)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
            {
                cur += 1;
            }
            out.push((i..cur, TokenKind::Number));
            i = cur;
            continue;
        }
        if is_ident_start(ch) {
            let mut cur = i + ch.len_utf8();
            while cur < end && peek_char_at(s, cur).is_some_and(|c| is_ident_continue(c) || c == '-')
            {
                cur += 1;
            }
            let word = &s[i..cur];
            let next_non_ws = s[cur..end]
                .find(|c: char| !c.is_whitespace())
                .map(|off| cur + off);
            if matches!(word, "true" | "false") {
                out.push((i..cur, TokenKind::Keyword));
            } else if next_non_ws.and_then(|p| peek_char_at(s, p)) == Some('=') {
                out.push((i..cur, TokenKind::Property));
            }
            i = cur;
            continue;
        }
        if ch == '=' {
            out.push((i..i + 1, TokenKind::Operator));
        }
        i += ch.len_utf8();
    }
}

pub(crate) fn tokenize_shell(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let mut line_start = 0usize;
    for line in s.split_inclusive('\n') {
        let line_end = line_start + line.len();
        let trimmed = line.trim_start();
        let base = line_start + (line.len() - trimmed.len());
        if trimmed.starts_with('#') {
            let end = line.trim_end_matches(['\r', '\n']).len() + line_start;
            out.push((base..end, TokenKind::Comment));
            line_start = line_end;
            continue;
        }
        let mut i = base;
        let mut first_word = true;
        while i < line_end {
            let Some(ch) = peek_char_at(s, i) else {
                break;
            };
            if ch.is_whitespace() {
                i += ch.len_utf8();
                continue;
            }
            if ch == '$' && first_word {
                out.push((i..i + 1, TokenKind::Operator));
                i += 1;
                continue;
            }
            if ch == '"' {
                let str_end = scan_quoted_string(s, i).min(line_end);
                out.push((i..str_end, TokenKind::String));
                i = str_end;
                first_word = false;
                continue;
            }
            if matches!(ch, '{' | '}' | '(' | ')' | '[' | ']' | ';') {
                i += 1;
                continue;
            }
            let mut cur = i;
            while cur < line_end
                && peek_char_at(s, cur).is_some_and(|c| {
                    !c.is_whitespace()
                        && !matches!(c, '"' | '{' | '}' | '(' | ')' | '[' | ']' | ';')
                })
            {
                cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
            }
            let token = &s[i..cur];
            if first_word {
                out.push((i..cur, TokenKind::Function));
                first_word = false;
            } else if token.starts_with('-') {
                out.push((i..cur, TokenKind::Property));
            } else if matches!(token, "add" | "build" | "run" | "test" | "check") {
                out.push((i..cur, TokenKind::Keyword));
            }
            i = cur;
        }
        line_start = line_end;
    }
    out
}
