//! Lossless UTF-8 Scanners for JSON / JSONC (`tokenize_json`) and TypeScript / JS (`tokenize_typescript`).

use std::ops::Range;

use crate::rust_lexer::{is_ident_continue, is_ident_start, peek_char_at, scan_quoted_string};
use crate::TokenKind;

const TS_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
    "from", "function", "if", "implements", "import", "in", "instanceof", "interface", "let",
    "namespace", "new", "null", "of", "override", "private", "protected", "public", "readonly",
    "return", "satisfies", "static", "super", "switch", "this", "throw", "true", "try", "type",
    "typeof", "undefined", "var", "void", "while", "yield",
];

const TS_PRIMITIVE_TYPES: &[&str] = &[
    "any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown",
    "Promise", "Record", "Partial", "Readonly", "Array", "Map", "Set",
];

fn scan_single_or_backtick_string(s: &str, start_quote: usize, quote: u8) -> usize {
    let mut cur = start_quote + 1;
    let bytes = s.as_bytes();
    while cur < bytes.len() {
        if bytes[cur] == b'\\' {
            cur += 1;
            if cur < bytes.len() {
                cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
            }
            continue;
        }
        if bytes[cur] == quote {
            return cur + 1;
        }
        cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
    }
    s.len()
}

fn scan_c_block_comment(s: &str, start: usize) -> usize {
    s.get(start + 2..)
        .and_then(|rest| rest.find("*/").map(|rel| start + 2 + rel + 2))
        .unwrap_or(s.len())
}

pub(crate) fn tokenize_json(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;

    while i < len {
        let rest = &s[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            out.push((i..end, TokenKind::Comment));
            i = end;
            continue;
        }
        if rest.starts_with("/*") {
            let end = scan_c_block_comment(s, i);
            out.push((i..end, TokenKind::Comment));
            i = end;
            continue;
        }
        if ch == '"' {
            let end = scan_quoted_string(s, i);
            let after_ws = s[end..].trim_start();
            let kind = if after_ws.starts_with(':') {
                TokenKind::Property
            } else {
                TokenKind::String
            };
            out.push((i..end, kind));
            i = end;
            continue;
        }
        if ch == '-' || ch.is_ascii_digit() {
            let next_ok = ch.is_ascii_digit()
                || peek_char_at(s, i + 1).is_some_and(|c| c.is_ascii_digit());
            if next_ok {
                let mut cur = i + 1;
                while let Some(nc) = peek_char_at(s, cur) {
                    if nc.is_ascii_digit() || matches!(nc, '.' | 'e' | 'E' | '+' | '-') {
                        cur += 1;
                    } else {
                        break;
                    }
                }
                out.push((i..cur, TokenKind::Number));
                i = cur;
                continue;
            }
        }
        if is_ident_start(ch) {
            let mut cur = i + ch.len_utf8();
            while let Some(nc) = peek_char_at(s, cur) {
                if is_ident_continue(nc) {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            if matches!(&s[i..cur], "true" | "false" | "null") {
                out.push((i..cur, TokenKind::Keyword));
            }
            i = cur;
            continue;
        }
        if matches!(ch, ':' | ',') {
            out.push((i..i + 1, TokenKind::Operator));
            i += 1;
            continue;
        }
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn tokenize_typescript(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;
    let mut prev_was_fn = false;

    while i < len {
        let rest = &s[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            let kind = if rest.starts_with("///") {
                TokenKind::DocComment
            } else {
                TokenKind::Comment
            };
            out.push((i..end, kind));
            i = end;
            continue;
        }
        if rest.starts_with("/*") {
            let end = scan_c_block_comment(s, i);
            let kind = if rest.starts_with("/**") && !rest.starts_with("/***") {
                TokenKind::DocComment
            } else {
                TokenKind::Comment
            };
            out.push((i..end, kind));
            i = end;
            continue;
        }
        if ch == '@' && peek_char_at(s, i + 1).is_some_and(is_ident_start) {
            let mut cur = i + 1;
            while let Some(nc) = peek_char_at(s, cur) {
                if is_ident_continue(nc) || nc == '.' {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            out.push((i..cur, TokenKind::Attribute));
            i = cur;
            continue;
        }
        if ch == '"' {
            let end = scan_quoted_string(s, i);
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch == '\'' {
            let end = scan_single_or_backtick_string(s, i, b'\'');
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch == '`' {
            let end = scan_single_or_backtick_string(s, i, b'`');
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut cur = i + 1;
            while let Some(nc) = peek_char_at(s, cur) {
                if nc.is_ascii_alphanumeric() || nc == '_' || nc == '.' {
                    cur += 1;
                } else {
                    break;
                }
            }
            out.push((i..cur, TokenKind::Number));
            i = cur;
            continue;
        }
        if is_ident_start(ch) || ch == '$' {
            let mut cur = i + ch.len_utf8();
            while let Some(nc) = peek_char_at(s, cur) {
                if is_ident_continue(nc) || nc == '$' {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            let word = &s[i..cur];
            let next_non_ws = s[cur..].trim_start();
            let is_fn_decl = prev_was_fn;
            prev_was_fn = false;

            if TS_KEYWORDS.contains(&word) {
                prev_was_fn = word == "function";
                out.push((i..cur, TokenKind::Keyword));
            } else if is_fn_decl || next_non_ws.starts_with('(') {
                out.push((i..cur, TokenKind::Function));
            } else if TS_PRIMITIVE_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                out.push((i..cur, TokenKind::Type));
            } else if next_non_ws.starts_with(':') && !next_non_ws.starts_with("::") {
                out.push((i..cur, TokenKind::Property));
            }
            i = cur;
            continue;
        }
        let multi_ops = ["===", "!==", "=>", "??", "?.", "&&", "||", "==", "!=", "<=", ">=", "..."];
        if let Some(op) = multi_ops.iter().find(|&&op| rest.starts_with(op)) {
            out.push((i..i + op.len(), TokenKind::Operator));
            i += op.len();
            continue;
        }
        if matches!(ch, '=' | '+' | '-' | '*' | '&' | '|' | '?' | '!' | '<' | '>' | ':') {
            out.push((i..i + 1, TokenKind::Operator));
            i += 1;
            continue;
        }
        i += ch.len_utf8();
    }
    out
}
