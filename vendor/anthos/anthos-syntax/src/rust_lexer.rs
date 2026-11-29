// ---------------------------------------------------------------------------
// Lossless Rust Scanner (`rustc_lexer`-aligned)
// ---------------------------------------------------------------------------

use std::ops::Range;

use crate::TokenKind;

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "Self", "self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while",
];

const PRIMITIVE_TYPES: &[&str] = &[
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64",
];

pub(crate) fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic() || (!ch.is_ascii() && ch.is_alphabetic())
}

pub(crate) fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric() || (!ch.is_ascii() && ch.is_alphanumeric())
}

pub(crate) fn peek_char_at(s: &str, idx: usize) -> Option<char> {
    s.get(idx..)?.chars().next()
}

fn skip_horizontal_ws_and_comments(s: &str, mut idx: usize) -> usize {
    while idx < s.len() {
        let rest = &s[idx..];
        if rest.starts_with("//") {
            match rest.find('\n') {
                Some(nl) => idx += nl + 1,
                None => return s.len(),
            }
        } else if rest.starts_with("/*") {
            idx = scan_block_comment(s, idx);
        } else if let Some(ch) = rest.chars().next() {
            if ch.is_whitespace() {
                idx += ch.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    idx
}

fn scan_block_comment(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start + 2;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
        } else {
            let ch_len = peek_char_at(s, i).map(char::len_utf8).unwrap_or(1);
            i += ch_len;
        }
    }
    i.min(s.len())
}

/// Attempt to scan a raw string starting at `idx` (`r"..."`, `r#"..."#`, `br#"..."#`).
fn try_scan_raw_string(s: &str, idx: usize) -> Option<usize> {
    let rest = s.get(idx..)?;
    let prefix_len = if rest.starts_with("br") || rest.starts_with("cr") {
        2
    } else if rest.starts_with('r') {
        1
    } else {
        return None;
    };

    let after_r = &rest[prefix_len..];
    let hashes = after_r.bytes().take_while(|&b| b == b'#').count();
    let after_hashes = after_r.get(hashes..)?;
    if !after_hashes.starts_with('"') {
        return None;
    }

    let mut cur = idx + prefix_len + hashes + 1;
    let bytes = s.as_bytes();
    while cur < bytes.len() {
        if bytes[cur] == b'"' {
            let tail = &s[cur + 1..];
            let closing_hashes = tail.bytes().take_while(|&b| b == b'#').count();
            if closing_hashes >= hashes {
                return Some(cur + 1 + hashes);
            }
        }
        let step = peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
        cur += step;
    }
    Some(s.len())
}

pub(crate) fn scan_quoted_string(s: &str, start_quote: usize) -> usize {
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
        if bytes[cur] == b'"' {
            return cur + 1;
        }
        cur += peek_char_at(s, cur).map(char::len_utf8).unwrap_or(1);
    }
    s.len()
}

pub(crate) fn tokenize_rust(s: &str) -> Vec<(Range<usize>, TokenKind)> {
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

        // 1. Line & Doc Comments
        if rest.starts_with("//") {
            let end = rest.find('\n').map(|nl| i + nl).unwrap_or(len);
            let is_doc = (rest.starts_with("///") && !rest.starts_with("////"))
                || rest.starts_with("//!");
            out.push((
                i..end,
                if is_doc {
                    TokenKind::DocComment
                } else {
                    TokenKind::Comment
                },
            ));
            i = end;
            continue;
        }

        // 2. Block & Doc Block Comments (nested)
        if rest.starts_with("/*") {
            let end = scan_block_comment(s, i);
            let is_doc = (rest.starts_with("/**") && !rest.starts_with("/***"))
                || rest.starts_with("/*!");
            out.push((
                i..end,
                if is_doc {
                    TokenKind::DocComment
                } else {
                    TokenKind::Comment
                },
            ));
            i = end;
            continue;
        }

        // 3. Attributes `#[...]` / `#![...]`
        if rest.starts_with("#[") || rest.starts_with("#![") {
            let mut cur = i + if rest.starts_with("#![") { 3 } else { 2 };
            let mut depth = 1usize;
            while cur < len && depth > 0 {
                let sub = &s[cur..];
                if sub.starts_with('"') {
                    cur = scan_quoted_string(s, cur);
                    continue;
                }
                let c = peek_char_at(s, cur).unwrap_or(' ');
                if c == '[' {
                    depth += 1;
                } else if c == ']' {
                    depth -= 1;
                }
                cur += c.len_utf8();
            }
            out.push((i..cur.min(len), TokenKind::Attribute));
            i = cur.min(len);
            continue;
        }

        // 4. Raw Strings (`r"..."`, `r#"..."#`, `br#"..."#`)
        if let Some(end) = try_scan_raw_string(s, i) {
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }

        // 5. Byte / C Quoted Strings (`b"..."`, `c"..."`, `"..."`)
        if (rest.starts_with("b\"") || rest.starts_with("c\"")) && rest.len() >= 2 {
            let end = scan_quoted_string(s, i + 1);
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }
        if ch == '"' {
            let end = scan_quoted_string(s, i);
            out.push((i..end, TokenKind::String));
            i = end;
            continue;
        }

        // 6. Character Literals vs Lifetimes (`'x'`, `'\n'` vs `'static`, `'a`, `'_`)
        if ch == '\'' || rest.starts_with("b'") {
            let quote_idx = if rest.starts_with("b'") { i + 1 } else { i };
            let after_quote = &s[quote_idx + 1..];
            if after_quote.starts_with('\\') {
                // Escaped character literal `'\\n'`, `'\\u{...}'`
                let mut cur = quote_idx + 2;
                while cur < len {
                    let c = peek_char_at(s, cur).unwrap_or('\n');
                    cur += c.len_utf8();
                    if c == '\'' || c == '\n' {
                        break;
                    }
                }
                out.push((i..cur.min(len), TokenKind::String));
                i = cur.min(len);
                continue;
            } else if let Some(first_c) = after_quote.chars().next() {
                let after_first = &after_quote[first_c.len_utf8()..];
                if after_first.starts_with('\'') && first_c != '\'' && first_c != '\n' {
                    // Single char literal `'a'`
                    let end = quote_idx + 1 + first_c.len_utf8() + 1;
                    out.push((i..end, TokenKind::String));
                    i = end;
                    continue;
                } else if quote_idx == i && is_ident_start(first_c) {
                    // Lifetime `'static`, `'a`, `'_`
                    let mut cur = i + 1 + first_c.len_utf8();
                    while let Some(nc) = peek_char_at(s, cur) {
                        if is_ident_continue(nc) {
                            cur += nc.len_utf8();
                        } else {
                            break;
                        }
                    }
                    out.push((i..cur, TokenKind::Lifetime));
                    i = cur;
                    continue;
                }
            }
        }

        // 7. Numeric Literals (`42`, `0xff`, `13.0_f32`)
        if ch.is_ascii_digit() {
            let mut cur = i + 1;
            let is_hex = rest.starts_with("0x") || rest.starts_with("0X");
            if is_hex {
                cur = (i + 2).min(len);
            }
            while let Some(nc) = peek_char_at(s, cur) {
                if nc.is_ascii_alphanumeric() || nc == '_' {
                    cur += 1;
                } else if nc == '.' && !is_hex {
                    // Include decimal point only when not a range `..` or method `.clamp()`
                    let after_dot = peek_char_at(s, cur + 1);
                    if after_dot.is_some_and(|d| d.is_ascii_digit()) {
                        cur += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            out.push((i..cur, TokenKind::Number));
            i = cur;
            continue;
        }

        // 8. Raw Identifiers (`r#type`) & Standard Identifiers
        let raw_prefix = if rest.starts_with("r#")
            && rest[2..].chars().next().is_some_and(is_ident_start)
        {
            2
        } else {
            0
        };

        if raw_prefix > 0 || is_ident_start(ch) {
            let ident_start = i + raw_prefix;
            let mut cur = ident_start;
            while let Some(nc) = peek_char_at(s, cur) {
                if is_ident_continue(nc) {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            let word = &s[ident_start..cur];
            let next_non_ws = skip_horizontal_ws_and_comments(s, cur);
            let next_ch = peek_char_at(s, next_non_ws);
            let is_fn_decl = prev_was_fn;
            prev_was_fn = false;

            let kind = if raw_prefix == 0 && RUST_KEYWORDS.contains(&word) {
                prev_was_fn = word == "fn";
                TokenKind::Keyword
            } else if next_ch == Some('!') && peek_char_at(s, next_non_ws + 1) != Some('=') {
                // Highlight `format!` including the trailing `!` when contiguous
                let end_with_bang = if next_non_ws == cur { cur + 1 } else { cur };
                out.push((i..end_with_bang, TokenKind::Macro));
                i = end_with_bang;
                continue;
            } else if is_fn_decl
                || next_ch == Some('(')
                || s.get(next_non_ws..).is_some_and(|t| t.starts_with("::<"))
            {
                TokenKind::Function
            } else if raw_prefix == 0
                && (PRIMITIVE_TYPES.contains(&word)
                    || word
                        .chars()
                        .next()
                        .is_some_and(|first| first.is_ascii_uppercase()))
            {
                TokenKind::Type
            } else {
                // Plain local variable / parameter — keep default foreground!
                i = cur;
                continue;
            };

            out.push((i..cur, kind));
            i = cur;
            continue;
        }

        // 9. Operators (`->`, `=>`, `::`, `&&`, `||`, `==`, `!=`, `<=`, `>=`, `=`, `+`, `-`, `*`, `&`, `|`)
        let two_char_ops = ["->", "=>", "::", "&&", "||", "==", "!=", "<=", ">=", ".."];
        if let Some(op) = two_char_ops.iter().find(|&&op| rest.starts_with(op)) {
            out.push((i..i + op.len(), TokenKind::Operator));
            i += op.len();
            continue;
        }
        if matches!(ch, '=' | '+' | '-' | '*' | '&' | '|' | '?' | '!' | '<' | '>') {
            out.push((i..i + 1, TokenKind::Operator));
            i += 1;
            continue;
        }

        i += ch.len_utf8();
    }

    out
}
