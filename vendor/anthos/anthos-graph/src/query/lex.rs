//! Lexer for Logseq simple-query DSL forms (`(...)`, `[...]`, `[[page]]`, `<% var %>`,
//! `#tag`, `#[[tag]]`, `"quoted string"`, and atoms).

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    Open,
    Close,
    BrackOpen,
    BrackClose,
    Quoted(String),
    PageRef(String),
    DynVar(String),
    HashTag(String),
    Atom(String),
}

pub(crate) fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let mut rest = src.trim();
    while !rest.is_empty() {
        let (tok, len) = match rest.as_bytes()[0] {
            b'(' => (Tok::Open, 1),
            b')' => (Tok::Close, 1),
            b'[' if rest.starts_with("[[") => {
                let end = rest[2..].find("]]").ok_or("unterminated [[page]]")?;
                (Tok::PageRef(rest[2..2 + end].trim().into()), end + 4)
            }
            b'[' => (Tok::BrackOpen, 1),
            b']' => (Tok::BrackClose, 1),
            b'<' if rest.starts_with("<%") => {
                let end = rest[2..].find("%>").ok_or("unterminated <% ... %> variable")?;
                (Tok::DynVar(rest[2..2 + end].trim().into()), end + 4)
            }
            b'"' => lex_quoted(rest)?,
            b'#' if rest.starts_with("#[[") => {
                let end = rest[3..].find("]]").ok_or("unterminated #[[tag]]")?;
                (Tok::HashTag(rest[3..3 + end].trim().into()), end + 5)
            }
            b'#' => {
                let after = &rest[1..];
                let end = after
                    .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']'))
                    .unwrap_or(after.len());
                if end == 0 {
                    return Err("empty `#tag`".into());
                }
                (Tok::HashTag(after[..end].into()), 1 + end)
            }
            _ => {
                let end = rest
                    .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']'))
                    .unwrap_or(rest.len());
                (Tok::Atom(rest[..end].into()), end)
            }
        };
        toks.push(tok);
        rest = rest[len..].trim_start();
    }
    Ok(toks)
}

fn lex_quoted(rest: &str) -> Result<(Tok, usize), String> {
    let mut out = String::new();
    let mut chars = rest[1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '\\' => {
                let (_, esc) = chars.next().ok_or("unterminated string escape")?;
                match esc {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
            '"' => return Ok((Tok::Quoted(out), 1 + idx + 1)),
            other => out.push(other),
        }
    }
    Err("unterminated string".into())
}
