//! Logseq mldoc-compatible inline markup lexer (`components/block.cljs` `inline` / `map-inline` ~L2060).
//!
//! Handles:
//! - Page refs `[[page]]` including nested `[[a [[b]]]]` and UUID refs `[[uuid]]`
//! - Tags `#tag` and `#[[multi word]]` with mldoc boundary rules (start of text, whitespace, `(`, `[`, `{`, quotes)
//! - Block refs `((uuid))`
//! - Macros `{{name args}}` (`embed`, `query`, `cards`, `renderer`)
//! - Markdown links `[label](url)`, `[label]([[page]])`, `[label](((uuid)))`, and bare `http(s)://` URLs
//! - Fenced code ` ```...``` ` and inline code `` `...` `` (excluding inner refs)
//! - Emphasis: `**bold**`, `*italic*`, `~~strike~~`, `==highlight==` / `^^highlight^^`
//! - Block-level prefixes: `# `..`###### ` headings and `> ` blockquotes.

use std::ops::Range;

use crate::parse::{parse_uuid, Token};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockStyle {
    Normal,
    Heading(u8),
    Quote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    Page(String),
    Block(u128),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Highlight(String),
    Code(String),
    PageRef(String),
    Tag(String),
    BlockRef(u128),
    Macro { name: String, args: String },
    Link { label: String, target: LinkTarget },
}

/// Detects a leading `# `..`###### ` heading or `> ` blockquote prefix and returns `(style, rest)`.
pub fn detect_block_style(text: &str) -> (BlockStyle, &str) {
    let trimmed = text.trim_start();
    if let Some(rest) = trimmed.strip_prefix("> ") {
        return (BlockStyle::Quote, rest);
    }
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        return (BlockStyle::Heading(hashes as u8), &trimmed[hashes + 1..]);
    }
    (BlockStyle::Normal, text)
}

/// Lexes `text` into byte-ranged [`InlineSpan`] items.
pub fn lex_inline_spanned(text: &str) -> Vec<(Range<usize>, InlineSpan)> {
    let b = text.as_bytes();
    let mut out: Vec<(Range<usize>, InlineSpan)> = Vec::new();
    let mut plain_start: Option<usize> = None;
    let mut i = 0;

    let flush_plain = |out: &mut Vec<(Range<usize>, InlineSpan)>, start: &mut Option<usize>, end: usize| {
        if let Some(s) = start.take() && end > s {
            out.push((s..end, InlineSpan::Plain(text[s..end].to_string())));
        }
    };

    while i < b.len() {
        let rest = &text[i..];

        // 1. Fenced code ` ```...``` ` or inline code `` `...` ``
        if b[i] == b'`' {
            let ticks = rest.bytes().take_while(|c| *c == b'`').count();
            let delim = &rest[..ticks];
            if let Some(end_rel) = rest[ticks..].find(delim) {
                flush_plain(&mut out, &mut plain_start, i);
                let (code_start, code_end) = (i + ticks, i + ticks + end_rel);
                let span_end = code_end + ticks;
                out.push((i..span_end, InlineSpan::Code(text[code_start..code_end].to_string())));
                i = span_end;
                continue;
            }
        }

        // 2. Macro `{{name args}}`
        if rest.starts_with("{{") && let Some(end_rel) = rest[2..].find("}}") {
            let inner = rest[2..2 + end_rel].trim();
            if !inner.is_empty() {
                flush_plain(&mut out, &mut plain_start, i);
                let (name, args) = inner.split_once(char::is_whitespace).map_or((inner, ""), |(n, a)| (n, a.trim()));
                let span_end = i + 2 + end_rel + 2;
                out.push((i..span_end, InlineSpan::Macro { name: name.to_string(), args: args.to_string() }));
                i = span_end;
                continue;
            }
        }

        // 3. Block reference `((uuid))`
        if rest.starts_with("((") && let Some(end_rel) = rest[2..].find("))") {
            if let Some(uuid) = parse_uuid(rest[2..2 + end_rel].trim()) {
                flush_plain(&mut out, &mut plain_start, i);
                let span_end = i + 2 + end_rel + 2;
                out.push((i..span_end, InlineSpan::BlockRef(uuid)));
                i = span_end;
                continue;
            }
        }

        // 4. Page reference `[[...]]` (supports nested `[[a [[b]]]]` and UUID `[[uuid]]`)
        if rest.starts_with("[[") && let Some((inner, span_end)) = match_balanced_brackets(text, i + 2) {
            let trimmed = inner.trim();
            if !trimmed.is_empty() {
                flush_plain(&mut out, &mut plain_start, i);
                let span = parse_uuid(trimmed).map_or_else(|| InlineSpan::PageRef(trimmed.to_string()), InlineSpan::BlockRef);
                out.push((i..span_end, span));
                i = span_end;
                continue;
            }
        }

        // 5. Tag `#[[multi word]]` or `#tag` with mldoc boundary rules
        if b[i] == b'#' && is_tag_boundary(text, i) && !is_priority_token(rest) {
            if rest.starts_with("#[[") {
                if let Some((inner, span_end)) = match_balanced_brackets(text, i + 3) {
                    let trimmed = inner.trim();
                    if !trimmed.is_empty() {
                        flush_plain(&mut out, &mut plain_start, i);
                        out.push((i..span_end, InlineSpan::Tag(trimmed.to_string())));
                        i = span_end;
                        continue;
                    }
                }
            } else {
                let end = rest[1..]
                    .find(|c: char| c.is_whitespace() || ",!?;\"'()[]{}<>".contains(c))
                    .map_or(text.len(), |j| i + 1 + j);
                let name = text[i + 1..end].trim_end_matches(['.', ':']);
                if !name.is_empty() && !name.starts_with('#') {
                    flush_plain(&mut out, &mut plain_start, i);
                    let span_end = i + 1 + name.len();
                    out.push((i..span_end, InlineSpan::Tag(name.to_string())));
                    i = span_end;
                    continue;
                }
            }
        }

        // 6. Markdown link `[label](target)`
        if b[i] == b'[' && !rest.starts_with("[[") && !is_priority_token(rest)
            && let Some((label, target, span_end)) = parse_markdown_link(text, i)
        {
            flush_plain(&mut out, &mut plain_start, i);
            out.push((i..span_end, InlineSpan::Link { label, target }));
            i = span_end;
            continue;
        }

        // 7. Bare URL `https://...` or `http://...`
        if (rest.starts_with("https://") || rest.starts_with("http://")) && is_tag_boundary(text, i) {
            let end = rest.find(|c: char| c.is_whitespace() || ")>\"']}".contains(c)).map_or(text.len(), |j| i + j);
            let url = text[i..end].trim_end_matches(['.', ',', ';', ':']);
            if url.len() > 8 {
                flush_plain(&mut out, &mut plain_start, i);
                let span_end = i + url.len();
                out.push((i..span_end, InlineSpan::Link { label: url.to_string(), target: LinkTarget::Url(url.to_string()) }));
                i = span_end;
                continue;
            }
        }

        // 8. Emphasis: `**bold**`, `~~strike~~`, `==highlight==`, `^^highlight^^`, `*italic*`
        if let Some((delim, make)) = match_emphasis_delim(rest)
            && let Some(end_rel) = rest[delim.len()..].find(delim)
            && end_rel > 0
        {
            let inner = &rest[delim.len()..delim.len() + end_rel];
            if !inner.starts_with(char::is_whitespace) && !inner.ends_with(char::is_whitespace) {
                flush_plain(&mut out, &mut plain_start, i);
                let span_end = i + delim.len() * 2 + end_rel;
                out.push((i..span_end, make(inner.to_string())));
                i = span_end;
                continue;
            }
        }

        plain_start.get_or_insert(i);
        i += rest.chars().next().map_or(1, char::len_utf8);
    }

    flush_plain(&mut out, &mut plain_start, text.len());
    out
}

pub fn lex_inline(text: &str) -> Vec<InlineSpan> {
    lex_inline_spanned(text).into_iter().map(|(_, s)| s).collect()
}

/// Extracts all graph reference tokens (`Page`, `Tag`, `Block`) with byte ranges from `text`.
pub fn extract_tokens(text: &str) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::new();
    for (range, span) in lex_inline_spanned(text) {
        match span {
            InlineSpan::PageRef(name) => collect_nested_page_tokens(range, &name, &mut out),
            InlineSpan::Tag(tag) => out.push((range, Token::Tag(tag))),
            InlineSpan::BlockRef(uuid) => out.push((range, Token::Block(uuid))),
            InlineSpan::Link { target, .. } => match target {
                LinkTarget::Page(p) => out.push((range, Token::Page(p))),
                LinkTarget::Block(u) => out.push((range, Token::Block(u))),
                LinkTarget::Url(_) => {}
            },
            InlineSpan::Macro { args, .. } => {
                for (_, tok) in extract_tokens(&args) {
                    out.push((range.clone(), tok));
                }
            }
            _ => {}
        }
    }
    out
}

fn collect_nested_page_tokens(outer_range: Range<usize>, name: &str, out: &mut Vec<(Range<usize>, Token)>) {
    let mut i = 0;
    while i < name.len() {
        if name[i..].starts_with("[[") && let Some((inner, end)) = match_balanced_brackets(name, i + 2) {
            let trimmed = inner.trim();
            if !trimmed.is_empty() {
                collect_nested_page_tokens((outer_range.start + 2 + i)..(outer_range.start + 2 + end), trimmed, out);
            }
            i = end;
            continue;
        }
        i += name[i..].chars().next().map_or(1, char::len_utf8);
    }
    out.push((outer_range, Token::Page(name.to_string())));
}

fn match_balanced_brackets(text: &str, inner_start: usize) -> Option<(&str, usize)> {
    let (mut depth, mut i) = (1usize, inner_start);
    let b = text.as_bytes();
    while i < b.len() {
        let rest = &text[i..];
        if rest.starts_with("[[") {
            depth += 1;
            i += 2;
        } else if rest.starts_with("]]") {
            depth -= 1;
            if depth == 0 {
                return Some((&text[inner_start..i], i + 2));
            }
            i += 2;
        } else if b[i] == b'\n' {
            return None;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

fn is_tag_boundary(text: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = text[..idx].chars().next_back().unwrap_or(' ');
    prev.is_whitespace() || matches!(prev, '(' | '[' | '{' | '"' | '\'' | '/' | '—' | '-')
}

fn is_priority_token(rest: &str) -> bool {
    rest.starts_with("[#A]") || rest.starts_with("[#B]") || rest.starts_with("[#C]")
}

fn parse_markdown_link(text: &str, start: usize) -> Option<(String, LinkTarget, usize)> {
    let rest = &text[start + 1..];
    let close_bracket = rest.find("](")?;
    if rest[..close_bracket].contains('\n') {
        return None;
    }
    let label = rest[..close_bracket].to_string();
    let after_open_paren = start + 1 + close_bracket + 2;
    let target_rest = &text[after_open_paren..];

    if let Some(after_dbl) = target_rest.strip_prefix("((")
        && let Some(end_uuid) = after_dbl.find(")))")
        && let Some(uuid) = parse_uuid(after_dbl[..end_uuid].trim())
    {
        return Some((label, LinkTarget::Block(uuid), after_open_paren + 2 + end_uuid + 3));
    }

    if target_rest.starts_with("[[")
        && let Some((page, after_brackets)) = match_balanced_brackets(text, after_open_paren + 2)
        && text[after_brackets..].starts_with(')')
    {
        let p = page.trim();
        let target = parse_uuid(p).map_or_else(|| LinkTarget::Page(p.to_string()), LinkTarget::Block);
        return Some((label, target, after_brackets + 1));
    }

    let close_paren = target_rest.find(')')?;
    let raw_target = target_rest[..close_paren].trim();
    if raw_target.is_empty() || raw_target.contains('\n') {
        return None;
    }
    Some((label, LinkTarget::Url(raw_target.to_string()), after_open_paren + close_paren + 1))
}

fn match_emphasis_delim(rest: &str) -> Option<(&'static str, fn(String) -> InlineSpan)> {
    if rest.starts_with("**") && !rest.starts_with("***") {
        Some(("**", InlineSpan::Bold))
    } else if rest.starts_with("~~") {
        Some(("~~", InlineSpan::Strike))
    } else if rest.starts_with("==") {
        Some(("==", InlineSpan::Highlight))
    } else if rest.starts_with("^^") {
        Some(("^^", InlineSpan::Highlight))
    } else if rest.starts_with('*') && !rest.starts_with("**") {
        Some(("*", InlineSpan::Italic))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::format_uuid;

    #[test]
    fn mldoc_tag_and_ref_fixtures() {
        let u = 0x0123_4567_89ab_4def_8123_4567_89ab_cdefu128;
        let uuid_str = format_uuid(u);

        let nested: Vec<Token> = extract_tokens("see [[topic [[subtopic]]]] now").into_iter().map(|(_, t)| t).collect();
        assert_eq!(nested, vec![Token::Page("subtopic".into()), Token::Page("topic [[subtopic]]".into())]);

        let tags: Vec<Token> = extract_tokens("(#alpha) [#beta] \"#gamma\" #[[multi word]] word#notatag")
            .into_iter().map(|(_, t)| t).collect();
        assert_eq!(tags, vec![Token::Tag("alpha".into()), Token::Tag("beta".into()), Token::Tag("gamma".into()), Token::Tag("multi word".into())]);

        let code_ex: Vec<Token> = extract_tokens("`[[ignored]] #nope` and ```[[also ignored]]``` but [[kept]]")
            .into_iter().map(|(_, t)| t).collect();
        assert_eq!(code_ex, vec![Token::Page("kept".into())]);

        let mixed_src = format!("(({uuid_str})) [[{uuid_str}]] [docs]([[Architecture]]) {{{{embed [[Roadmap]]}}}}");
        let mixed: Vec<Token> = extract_tokens(&mixed_src).into_iter().map(|(_, t)| t).collect();
        assert_eq!(mixed, vec![Token::Block(u), Token::Block(u), Token::Page("Architecture".into()), Token::Page("Roadmap".into())]);

        let (style, body) = detect_block_style("## **Bold** and *italic* and ==mark==");
        assert_eq!(style, BlockStyle::Heading(2));
        let spans = lex_inline(body);
        assert!(spans.contains(&InlineSpan::Bold("Bold".into())));
        assert!(spans.contains(&InlineSpan::Italic("italic".into())));
        assert!(spans.contains(&InlineSpan::Highlight("mark".into())));
    }
}
