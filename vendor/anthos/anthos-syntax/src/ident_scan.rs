//! Lexical Token-Safe Identifier Scanner & Replacer (`anthos_syntax::ident_scan`).
//!
//! Scans exact identifier occurrences across Rust, TypeScript/JS, Python, Shell, and TOML while
//! skipping string literals (quoted, raw, template, triple-quoted), char literals, line/block/doc
//! comments, lifetimes, numbers, and Rust `#[...]` attribute metadata so `find_references` and
//! `rename_symbol` never corrupt comments, strings, or substrings.

use std::ops::Range;

use crate::rust_lexer::{is_ident_continue, is_ident_start, peek_char_at};
use crate::{tokenize, SyntaxLang, TokenKind};

/// Returns `true` when `ident` is a syntactically valid identifier for `lang`.
pub fn is_valid_identifier(ident: &str, lang: SyntaxLang) -> bool {
    let trimmed = if lang == SyntaxLang::Rust {
        ident.strip_prefix("r#").unwrap_or(ident)
    } else {
        ident
    };
    if trimmed.is_empty() {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let allow_dollar = lang == SyntaxLang::TypeScript;
    if !(is_ident_start(first) || (allow_dollar && first == '$')) {
        return false;
    }
    chars.all(|c| is_ident_continue(c) || (allow_dollar && c == '$'))
}

/// Extracts the identifier at `(line_1based, col_1based)` in `source` (if the cursor sits on one).
pub fn identifier_at_position(
    source: &str,
    lang: SyntaxLang,
    line_1based: u32,
    col_1based: u32,
) -> Option<String> {
    let target_line = line_1based.saturating_sub(1) as usize;
    let line_str = source.lines().nth(target_line)?;
    let target_char_idx = col_1based.saturating_sub(1) as usize;
    let allow_dollar = lang == SyntaxLang::TypeScript;
    let is_cont = |c: char| is_ident_continue(c) || (allow_dollar && c == '$');

    let char_offsets: Vec<(usize, char)> = line_str.char_indices().collect();
    if char_offsets.is_empty() {
        return None;
    }
    let probe = target_char_idx.min(char_offsets.len() - 1);
    let idx = if is_cont(char_offsets[probe].1) {
        probe
    } else if probe > 0 && is_cont(char_offsets[probe - 1].1) {
        probe - 1
    } else {
        return None;
    };

    let mut start = idx;
    while start > 0 && is_cont(char_offsets[start - 1].1) {
        start -= 1;
    }
    let mut end = idx;
    while end + 1 < char_offsets.len() && is_cont(char_offsets[end + 1].1) {
        end += 1;
    }
    let byte_start = char_offsets[start].0;
    let byte_end = char_offsets[end].0 + char_offsets[end].1.len_utf8();
    let candidate = &line_str[byte_start..byte_end];
    is_valid_identifier(candidate, lang).then(|| candidate.to_string())
}

/// Returns sorted, non-overlapping byte ranges for every exact code identifier occurrence matching
/// `ident` in `source`, strictly excluding comments, strings, char literals, numbers, lifetimes,
/// and `#`-attributes.
pub fn find_identifier_occurrences(
    source: &str,
    lang: SyntaxLang,
    ident: &str,
) -> Vec<Range<usize>> {
    let clean_ident = if lang == SyntaxLang::Rust {
        ident.strip_prefix("r#").unwrap_or(ident)
    } else {
        ident
    };
    if !is_valid_identifier(clean_ident, lang) {
        return Vec::new();
    }

    let tokens = tokenize(source, lang);
    let mut tok_idx = 0usize;
    let mut hits = Vec::new();
    let len = source.len();
    let mut i = 0usize;
    let allow_dollar = lang == SyntaxLang::TypeScript;

    while i < len {
        while tok_idx < tokens.len() && tokens[tok_idx].0.end <= i {
            tok_idx += 1;
        }
        if tok_idx < tokens.len() && tokens[tok_idx].0.start <= i {
            let (ref span, kind) = tokens[tok_idx];
            match kind {
                TokenKind::String
                | TokenKind::Comment
                | TokenKind::DocComment
                | TokenKind::Lifetime
                | TokenKind::Number => {
                    i = span.end.max(i + 1).min(len);
                    continue;
                }
                TokenKind::Property if lang == SyntaxLang::Json => {
                    i = span.end.max(i + 1).min(len);
                    continue;
                }
                TokenKind::Attribute => {
                    let slice = &source[span.clone()];
                    if slice.starts_with('@') {
                        // Decorator `@ident` or `@pkg.ident`: inspect identifier after `@`.
                        let sub = &slice[1..];
                        if sub == clean_ident {
                            hits.push((span.start + 1)..span.end);
                        }
                    }
                    i = span.end.max(i + 1).min(len);
                    continue;
                }
                _ => {}
            }
        }

        let rest = &source[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };

        if lang == SyntaxLang::Rust
            && rest.starts_with("r#")
            && rest[2..].chars().next().is_some_and(is_ident_start)
        {
            let ident_start = i + 2;
            let mut cur = ident_start;
            while let Some(nc) = peek_char_at(source, cur) {
                if is_ident_continue(nc) {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            if &source[ident_start..cur] == clean_ident {
                hits.push(ident_start..cur);
            }
            i = cur;
            continue;
        }

        if is_ident_start(ch) || (allow_dollar && ch == '$') {
            let mut cur = i + ch.len_utf8();
            while let Some(nc) = peek_char_at(source, cur) {
                if is_ident_continue(nc) || (allow_dollar && nc == '$') {
                    cur += nc.len_utf8();
                } else {
                    break;
                }
            }
            if &source[i..cur] == clean_ident {
                hits.push(i..cur);
            }
            i = cur;
            continue;
        }

        i += ch.len_utf8();
    }

    hits
}

/// Replaces every exact lexical identifier occurrence of `old_ident` with `new_ident` in `O(N)`,
/// returning `(updated_source, replacement_count)`.
pub fn replace_identifier_occurrences(
    source: &str,
    lang: SyntaxLang,
    old_ident: &str,
    new_ident: &str,
) -> (String, usize) {
    let ranges = find_identifier_occurrences(source, lang, old_ident);
    if ranges.is_empty() {
        return (source.to_string(), 0);
    }
    let count = ranges.len();
    let mut out = String::with_capacity(source.len() + count * new_ident.len());
    let mut cursor = 0usize;
    for r in ranges {
        out.push_str(&source[cursor..r.start]);
        out.push_str(new_ident);
        cursor = r.end;
    }
    out.push_str(&source[cursor..]);
    (out, count)
}
