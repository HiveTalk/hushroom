//! Lossless UTF-8 Scanners for Go, C/C++, and HTML/XML (`anthos_syntax::sys_web_lexers`).

use std::ops::Range;

use crate::rust_lexer::{is_ident_continue, is_ident_start, peek_char_at, scan_quoted_string};
use crate::TokenKind;

pub(crate) fn scan_number(s: &str, start: usize) -> usize {
    let mut cur = start;
    let bytes = s.as_bytes();
    while cur < bytes.len()
        && (bytes[cur].is_ascii_alphanumeric() || matches!(bytes[cur], b'.' | b'_'))
    {
        cur += 1;
    }
    cur
}

const GO_KEYWORDS: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for",
    "func", "go", "goto", "if", "import", "interface", "map", "package", "range", "return",
    "select", "struct", "switch", "type", "var", "true", "false", "nil", "iota",
];

const GO_TYPES: &[&str] = &[
    "any", "bool", "byte", "comparable", "complex64", "complex128", "error", "float32", "float64",
    "int", "int8", "int16", "int32", "int64", "rune", "string", "uint", "uint8", "uint16",
    "uint32", "uint64", "uintptr",
];

const CPP_KEYWORDS: &[&str] = &[
    "alignas", "alignof", "auto", "bool", "break", "case", "catch", "char", "class", "const",
    "constexpr", "consteval", "continue", "default", "delete", "do", "double", "else", "enum",
    "explicit", "export", "extern", "false", "float", "for", "friend", "goto", "if", "inline",
    "int", "long", "mutable", "namespace", "new", "noexcept", "nullptr", "operator", "override",
    "private", "protected", "public", "return", "short", "signed", "sizeof", "static", "struct",
    "switch", "template", "this", "throw", "true", "try", "typedef", "typename", "union",
    "unsigned", "using", "virtual", "void", "volatile", "while",
];

const CPP_TYPES: &[&str] = &[
    "size_t", "ssize_t", "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t",
    "uint32_t", "uint64_t", "intptr_t", "uintptr_t", "string", "string_view", "vector", "unique_ptr",
    "shared_ptr", "optional", "span",
];

pub(crate) fn scan_c_block_comment(s: &str, start: usize) -> usize {
    s.get(start + 2..)
        .and_then(|r| r.find("*/").map(|rel| start + 2 + rel + 2))
        .unwrap_or(s.len())
}

pub(crate) fn scan_delim_quote(s: &str, start: usize, quote: u8, escape: bool) -> usize {
    let mut cur = start + 1;
    let bytes = s.as_bytes();
    while cur < bytes.len() {
        if escape && bytes[cur] == b'\\' {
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

pub(crate) fn scan_ident(s: &str, start: usize, ch: char) -> usize {
    let mut cur = start + ch.len_utf8();
    while let Some(nc) = peek_char_at(s, cur) {
        if is_ident_continue(nc) {
            cur += nc.len_utf8();
        } else {
            break;
        }
    }
    cur
}

pub(crate) fn tokenize_go(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;
    while i < len {
        let rest = &s[i..];
        let Some(ch) = rest.chars().next() else { break };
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
        if ch == '"' || ch == '\'' || ch == '`' {
            let end = if ch == '`' {
                scan_delim_quote(s, i, b'`', false)
            } else if ch == '\'' {
                scan_delim_quote(s, i, b'\'', true)
            } else {
                scan_quoted_string(s, i)
            };
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let end = scan_number(s, i);
            out.push((i..end, TokenKind::Number));
            i = end;
            continue;
        }
        if is_ident_start(ch) {
            let end = scan_ident(s, i, ch);
            let word = &s[i..end];
            if GO_KEYWORDS.contains(&word) {
                out.push((i..end, TokenKind::Keyword));
            } else if GO_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                out.push((i..end, TokenKind::Type));
            } else if s[end..].trim_start().starts_with('(') {
                out.push((i..end, TokenKind::Function));
            }
            i = end;
            continue;
        }
        if matches!(ch, '+' | '-' | '*' | '/' | '=' | '!' | '<' | '>' | '&' | '|' | ':' | '.') {
            out.push((i..i + 1, TokenKind::Operator));
        }
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn tokenize_cpp(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;
    while i < len {
        let rest = &s[i..];
        let Some(ch) = rest.chars().next() else { break };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            let kind = if rest.starts_with("///") {
                TokenKind::DocComment
            } else {
                TokenKind::Comment
            };
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            out.push((i..end, kind));
            i = end;
            continue;
        }
        if rest.starts_with("/*") {
            let kind = if rest.starts_with("/**") {
                TokenKind::DocComment
            } else {
                TokenKind::Comment
            };
            let end = scan_c_block_comment(s, i);
            out.push((i..end, kind));
            i = end;
            continue;
        }
        if ch == '#' && s[..i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty()) {
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            out.push((i..end, TokenKind::Attribute));
            i = end;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let end = if ch == '"' {
                scan_quoted_string(s, i)
            } else {
                scan_delim_quote(s, i, b'\'', true)
            };
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let end = scan_number(s, i);
            out.push((i..end, TokenKind::Number));
            i = end;
            continue;
        }
        if is_ident_start(ch) {
            let end = scan_ident(s, i, ch);
            let word = &s[i..end];
            if CPP_KEYWORDS.contains(&word) {
                out.push((i..end, TokenKind::Keyword));
            } else if CPP_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                out.push((i..end, TokenKind::Type));
            } else if s[end..].trim_start().starts_with('(') {
                out.push((i..end, TokenKind::Function));
            }
            i = end;
            continue;
        }
        if matches!(ch, '+' | '-' | '*' | '/' | '=' | '!' | '<' | '>' | '&' | '|' | ':') {
            out.push((i..i + 1, TokenKind::Operator));
        }
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn tokenize_html(s: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let len = s.len();
    let mut i = 0usize;
    while i < len {
        let rest = &s[i..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map(|p| i + p + 3).unwrap_or(len);
            out.push((i..end, TokenKind::Comment));
            i = end;
            continue;
        }
        if rest.starts_with("<!") {
            let end = rest.find('>').map(|p| i + p + 1).unwrap_or(len);
            out.push((i..end, TokenKind::Attribute));
            i = end;
            continue;
        }
        if rest.starts_with('<') {
            let tag_close = rest.find('>').map(|p| i + p + 1).unwrap_or(len);
            let mut cur = i + 1;
            if s.as_bytes().get(cur) == Some(&b'/') {
                cur += 1;
            }
            let name_start = cur;
            while cur < tag_close
                && s[cur..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':'))
            {
                cur += s[cur..].chars().next().unwrap().len_utf8();
            }
            if cur > name_start {
                out.push((name_start..cur, TokenKind::Keyword));
            }
            while cur < tag_close {
                let b = s.as_bytes()[cur];
                if b == b'"' || b == b'\'' {
                    let end = scan_delim_quote(s, cur, b, false).min(tag_close);
                    out.push((cur..end, TokenKind::String));
                    cur = end;
                } else if b.is_ascii_alphabetic() {
                    let a_start = cur;
                    while cur < tag_close
                        && (s.as_bytes()[cur].is_ascii_alphanumeric()
                            || matches!(s.as_bytes()[cur], b'-' | b'_' | b':'))
                    {
                        cur += 1;
                    }
                    out.push((a_start..cur, TokenKind::Property));
                } else {
                    cur += s[cur..].chars().next().map_or(1, char::len_utf8);
                }
            }
            i = tag_close;
            continue;
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}
