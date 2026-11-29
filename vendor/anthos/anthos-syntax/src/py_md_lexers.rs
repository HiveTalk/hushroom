//! Lossless UTF-8 Scanners for Python (`tokenize_python`) and Markdown (`tokenize_markdown`).

use std::ops::Range;

use crate::rust_lexer::{is_ident_continue, is_ident_start, peek_char_at, scan_quoted_string};
use crate::TokenKind;

const PY_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "match", "case", "nonlocal", "not", "or", "pass", "raise",
    "return", "self", "cls", "try", "while", "with", "yield",
];

const PY_TYPES: &[&str] = &[
    "int", "float", "str", "bool", "bytes", "list", "dict", "set", "tuple", "object", "Any",
    "Optional", "Union", "Callable", "Sequence", "Iterable", "Path",
];

fn scan_py_string(s: &str, quote_pos: usize) -> (usize, bool) {
    let rest = &s[quote_pos..];
    if rest.starts_with("\"\"\"") {
        let end = rest[3..]
            .find("\"\"\"")
            .map(|rel| quote_pos + 3 + rel + 3)
            .unwrap_or(s.len());
        return (end, true);
    }
    if rest.starts_with("'''") {
        let end = rest[3..]
            .find("'''")
            .map(|rel| quote_pos + 3 + rel + 3)
            .unwrap_or(s.len());
        return (end, true);
    }
    if rest.starts_with('"') {
        return (scan_quoted_string(s, quote_pos), false);
    }
    let mut cur = quote_pos + 1;
    let bytes = s.as_bytes();
    while cur < bytes.len() {
        if bytes[cur] == b'\\' {
            cur += 1;
            if cur < bytes.len() {
                cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
            }
            continue;
        }
        if bytes[cur] == b'\'' || bytes[cur] == b'\n' {
            return ((cur + usize::from(bytes[cur] == b'\'')).min(s.len()), false);
        }
        cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
    }
    (s.len(), false)
}

pub(crate) fn tokenize_python(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;
    let mut prev_decl: Option<&str> = None;

    while i < len {
        let rest = &s[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '#' {
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            out.push((i..end, TokenKind::Comment));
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
        let str_prefix_len = if rest.len() >= 3
            && matches!(
                &rest.as_bytes()[..2],
                b"fr" | b"rf" | b"br" | b"rb" | b"FR" | b"RF"
            )
            && matches!(rest.as_bytes()[2], b'"' | b'\'')
        {
            Some(2usize)
        } else if rest.len() >= 2
            && matches!(rest.as_bytes()[0], b'f' | b'r' | b'b' | b'u' | b'F' | b'R' | b'B')
            && matches!(rest.as_bytes()[1], b'"' | b'\'')
        {
            Some(1usize)
        } else if matches!(ch, '"' | '\'') {
            Some(0usize)
        } else {
            None
        };
        if let Some(plen) = str_prefix_len {
            let (end, is_triple) = scan_py_string(s, i + plen);
            let kind = if is_triple && plen == 0 {
                TokenKind::DocComment
            } else {
                TokenKind::String
            };
            out.push((i..end, kind));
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
        if is_ident_start(ch) {
            let mut cur = i + ch.len_utf8();
            while let Some(nc) = peek_char_at(s, cur) {
                if is_ident_continue(nc) {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            let word = &s[i..cur];
            let next_non_ws = s[cur..].trim_start();
            let decl = prev_decl.take();

            if PY_KEYWORDS.contains(&word) {
                if matches!(word, "def" | "class") {
                    prev_decl = Some(word);
                }
                out.push((i..cur, TokenKind::Keyword));
            } else if decl == Some("class") {
                out.push((i..cur, TokenKind::Type));
            } else if decl == Some("def") || next_non_ws.starts_with('(') {
                out.push((i..cur, TokenKind::Function));
            } else if PY_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                out.push((i..cur, TokenKind::Type));
            }
            i = cur;
            continue;
        }
        let ops = ["->", "==", "!=", "<=", ">=", "**", "//", ":="];
        if let Some(op) = ops.iter().find(|&&op| rest.starts_with(op)) {
            out.push((i..i + op.len(), TokenKind::Operator));
            i += op.len();
            continue;
        }
        if matches!(ch, '=' | '+' | '-' | '*' | '/' | '%' | ':' | '<' | '>') {
            out.push((i..i + 1, TokenKind::Operator));
            i += 1;
            continue;
        }
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn tokenize_markdown(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let mut line_start = 0usize;
    let mut in_fence = false;

    for raw_line in s.split_inclusive('\n') {
        let line_end = line_start + raw_line.len();
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let line_content_end = line_start + line.len();
        let trimmed = line.trim_start();
        let ws_pad = line.len() - trimmed.len();
        let base = line_start + ws_pad;

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if line_content_end > base {
                out.push((base..line_content_end, TokenKind::Attribute));
            }
            in_fence = !in_fence;
            line_start = line_end;
            continue;
        }
        if in_fence {
            if line_content_end > base {
                out.push((base..line_content_end, TokenKind::String));
            }
            line_start = line_end;
            continue;
        }
        if trimmed.starts_with('#') {
            let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
            if hashes <= 6 && trimmed.get(hashes..).is_some_and(|r| r.is_empty() || r.starts_with(' ')) {
                out.push((base..line_content_end, TokenKind::Keyword));
                line_start = line_end;
                continue;
            }
        }
        if trimmed.starts_with('>') && line_content_end > base {
            out.push((base..line_content_end, TokenKind::DocComment));
            line_start = line_end;
            continue;
        }

        let mut i = base;
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
            out.push((base..base + 1, TokenKind::Operator));
            i = base + 2;
        }
        tokenize_markdown_inline(s, i, line_content_end, &mut out);
        line_start = line_end;
    }
    out
}

fn tokenize_markdown_inline(
    s: &str,
    mut i: usize,
    end: usize,
    out: &mut Vec<(Range<usize>, TokenKind)>,
) {
    while i < end {
        let rest = &s[i..end];
        if rest.starts_with('`') {
            if let Some(close_rel) = rest[1..].find('`') {
                let close = i + 1 + close_rel + 1;
                out.push((i..close, TokenKind::String));
                i = close;
                continue;
            }
        }
        if rest.starts_with("**") {
            if let Some(close_rel) = rest[2..].find("**") {
                let close = i + 2 + close_rel + 2;
                out.push((i..close, TokenKind::Type));
                i = close;
                continue;
            }
        }
        if rest.starts_with('[')
            && let Some(rb) = rest.find("](")
            && let Some(rp) = rest[rb + 2..].find(')')
        {
            let txt_end = i + rb + 1;
            let url_end = i + rb + 2 + rp + 1;
            out.push((i..txt_end, TokenKind::Function));
            out.push((txt_end..url_end, TokenKind::Property));
            i = url_end;
            continue;
        }
        i += peek_char_at(s, i).map(char::len_utf8).unwrap_or(1);
    }
}
