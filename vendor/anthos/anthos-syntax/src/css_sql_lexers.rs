//! Lossless UTF-8 Scanners for CSS and SQL (`anthos_syntax::css_sql_lexers`).

use std::ops::Range;

use crate::rust_lexer::is_ident_start;
use crate::sys_web_lexers::{scan_c_block_comment, scan_delim_quote, scan_ident, scan_number};
use crate::TokenKind;

const SQL_KEYWORDS: &[&str] = &[
    "ALL", "ALTER", "AND", "AS", "ASC", "BEGIN", "BETWEEN", "BY", "CASE", "CHECK", "COMMIT",
    "CONSTRAINT", "CREATE", "DEFAULT", "DELETE", "DESC", "DISTINCT", "DROP", "ELSE", "END",
    "EXISTS", "FALSE", "FOREIGN", "FROM", "FULL", "FUNCTION", "GROUP", "HAVING", "IF", "IN",
    "INDEX", "INNER", "INSERT", "INTO", "IS", "JOIN", "KEY", "LEFT", "LIKE", "LIMIT", "NOT",
    "NULL", "OFFSET", "ON", "OR", "ORDER", "OUTER", "PRIMARY", "REFERENCES", "REPLACE",
    "RETURNING", "RIGHT", "ROLLBACK", "SELECT", "SET", "TABLE", "THEN", "TRUE", "UNION", "UNIQUE",
    "UPDATE", "VALUES", "VIEW", "WHEN", "WHERE", "WITH",
];

const SQL_TYPES: &[&str] = &[
    "BIGINT", "BLOB", "BOOL", "BOOLEAN", "CHAR", "DATE", "DECIMAL", "DOUBLE", "FLOAT", "INT",
    "INTEGER", "JSON", "JSONB", "NUMERIC", "REAL", "SERIAL", "SMALLINT", "TEXT", "TIME",
    "TIMESTAMP", "TIMESTAMPTZ", "UUID", "VARCHAR",
];

pub(crate) fn tokenize_css(s: &str) -> Vec<(Range<usize>, TokenKind)> {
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
        if rest.starts_with("/*") {
            let end = scan_c_block_comment(s, i);
            out.push((i..end, TokenKind::Comment));
            i = end;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let end = scan_delim_quote(s, i, ch as u8, true);
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch == '@' {
            let end = scan_ident(s, i + 1, 'a');
            out.push((i..end, TokenKind::Keyword));
            i = end;
            continue;
        }
        if ch == '#' && s.as_bytes().get(i + 1).is_some_and(u8::is_ascii_hexdigit) {
            let mut end = i + 1;
            while end < len && s.as_bytes()[end].is_ascii_hexdigit() {
                end += 1;
            }
            out.push((i..end, TokenKind::Number));
            i = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut end = scan_number(s, i);
            while end < len && (s.as_bytes()[end].is_ascii_alphabetic() || s.as_bytes()[end] == b'%')
            {
                end += 1;
            }
            out.push((i..end, TokenKind::Number));
            i = end;
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '-' || ch == '_' {
            let mut end = i + 1;
            while end < len
                && (s.as_bytes()[end].is_ascii_alphanumeric()
                    || matches!(s.as_bytes()[end], b'-' | b'_'))
            {
                end += 1;
            }
            let word = &s[i..end];
            if s[end..].trim_start().starts_with(':') || word.starts_with("--") {
                out.push((i..end, TokenKind::Property));
            }
            i = end;
            continue;
        }
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn tokenize_sql(s: &str) -> Vec<(Range<usize>, TokenKind)> {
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
        if rest.starts_with("--") {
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
        if ch == '\'' {
            let end = scan_delim_quote(s, i, b'\'', false);
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch == '"' {
            let end = scan_delim_quote(s, i, b'"', false);
            out.push((i..end, TokenKind::Property));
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
            let upper = s[i..end].to_ascii_uppercase();
            if SQL_KEYWORDS.contains(&upper.as_str()) {
                out.push((i..end, TokenKind::Keyword));
            } else if SQL_TYPES.contains(&upper.as_str()) {
                out.push((i..end, TokenKind::Type));
            } else if s[end..].trim_start().starts_with('(') {
                out.push((i..end, TokenKind::Function));
            }
            i = end;
            continue;
        }
        if matches!(ch, '=' | '<' | '>' | '!' | '+' | '-' | '*' | '/') {
            out.push((i..i + 1, TokenKind::Operator));
        }
        i += ch.len_utf8();
    }
    out
}
