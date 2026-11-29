//! Brace-balanced structural outline extractors for Rust, TypeScript/JS, and JSON.

use super::{LineSlice, OutlineSymbol, OutlineSymbolKind};

/// Counts net `{` minus `}` on `line`, ignoring braces inside `//` comments, `/* ... */` block
/// comments, and `"..."` / `'...'` / `` `...` `` string literals.
pub(super) fn scan_line_brace_delta(line: &str, in_block_comment: &mut bool) -> (i32, bool) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut delta = 0i32;
    let mut saw_open = false;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        if matches!(bytes[i], b'"' | b'`') {
            let q = bytes[i];
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'{' {
            delta += 1;
            saw_open = true;
        } else if bytes[i] == b'}' {
            delta -= 1;
        }
        i += 1;
    }
    (delta, saw_open)
}

pub(super) fn find_brace_block_end(lines: &[LineSlice<'_>], start_idx: usize, start_depth: i32) -> usize {
    let mut depth = start_depth;
    let mut in_comment = false;
    let mut opened = false;

    for (idx, ln) in lines.iter().enumerate().skip(start_idx) {
        let (d, saw_open) = scan_line_brace_delta(ln.raw, &mut in_comment);
        if saw_open {
            opened = true;
        }
        depth += d;
        if opened && depth <= start_depth {
            return idx;
        }
        if !opened && ln.raw.trim_end().ends_with(';') {
            return idx;
        }
    }
    start_idx
}

fn strip_rust_vis_and_qualifiers(mut s: &str) -> &str {
    loop {
        let t = s.trim_start();
        if let Some(after_pub) = t.strip_prefix("pub") {
            if after_pub.starts_with('(')
                && let Some(close) = after_pub.find(')')
            {
                s = &after_pub[close + 1..];
                continue;
            } else if after_pub.starts_with(char::is_whitespace) {
                s = after_pub;
                continue;
            }
        }
        let mut matched = false;
        for kw in ["default ", "async ", "unsafe ", "const "] {
            if let Some(rest) = t.strip_prefix(kw) {
                s = rest;
                matched = true;
                break;
            }
        }
        if !matched && let Some(after_ext) = t.strip_prefix("extern ") {
            let ae = after_ext.trim_start();
            if ae.starts_with('"')
                && let Some(q2) = ae[1..].find('"')
            {
                s = &ae[1 + q2 + 1..];
                continue;
            }
            s = ae;
            continue;
        }
        if !matched {
            return t;
        }
    }
}

fn parse_rust_decl(trimmed: &str, in_impl_or_trait: bool) -> Option<(OutlineSymbolKind, String)> {
    if let Some(rest) = trimmed.strip_prefix("macro_rules!") {
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        return (!name.is_empty()).then_some((OutlineSymbolKind::Function, format!("{name}!")));
    }
    let core = strip_rust_vis_and_qualifiers(trimmed);
    for (kw, kind) in [
        ("fn ", if in_impl_or_trait { OutlineSymbolKind::Method } else { OutlineSymbolKind::Function }),
        ("struct ", OutlineSymbolKind::Struct),
        ("enum ", OutlineSymbolKind::Enum),
        ("trait ", OutlineSymbolKind::Trait),
        ("mod ", OutlineSymbolKind::Module),
        ("type ", OutlineSymbolKind::TypeAlias),
        ("const ", OutlineSymbolKind::Constant),
        ("static ", OutlineSymbolKind::Constant),
    ] {
        if let Some(rest) = core.strip_prefix(kw) {
            let ident: String = rest
                .trim_start()
                .trim_start_matches("r#")
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !ident.is_empty() && ident != "_" {
                return Some((kind, ident));
            }
        }
    }
    if core.starts_with("impl<") || core.starts_with("impl ") {
        let header = core
            .split('{')
            .next()
            .unwrap_or(core)
            .split("where ")
            .next()
            .unwrap_or(core)
            .trim();
        return Some((OutlineSymbolKind::Impl, header.to_string()));
    }
    None
}

pub(super) fn extract_rust_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;
    let mut container_stack: Vec<(i32, String)> = Vec::new();

    for (idx, ln) in lines.iter().enumerate() {
        while container_stack.last().is_some_and(|(d, _)| brace_depth <= *d) {
            container_stack.pop();
        }
        let trimmed = ln.raw.trim();
        if !in_block_comment
            && !trimmed.is_empty()
            && !trimmed.starts_with("//")
            && !trimmed.starts_with('#')
            && brace_depth <= 1
        {
            let in_container = !container_stack.is_empty();
            if let Some((kind, name)) = parse_rust_decl(trimmed, in_container) {
                let end_idx = find_brace_block_end(lines, idx, brace_depth);
                let sig = trimmed.trim_end_matches('{').trim().to_string();
                let parent = container_stack.last().map(|(_, p)| p.clone());
                let depth = container_stack.len();
                out.push(OutlineSymbol {
                    name: name.clone(),
                    kind,
                    signature: sig,
                    start_line: ln.line_no,
                    end_line: lines[end_idx].line_no,
                    start_byte: ln.start_byte,
                    end_byte: lines[end_idx].end_byte,
                    depth,
                    parent,
                });
                if matches!(
                    kind,
                    OutlineSymbolKind::Impl | OutlineSymbolKind::Trait | OutlineSymbolKind::Module
                ) && ln.raw.contains('{')
                    && end_idx > idx
                {
                    container_stack.push((brace_depth, name));
                }
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_block_comment);
        brace_depth = (brace_depth + delta).max(0);
    }
    out
}

pub(super) fn extract_ts_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;
    let mut class_stack: Vec<(i32, String)> = Vec::new();

    for (idx, ln) in lines.iter().enumerate() {
        while class_stack.last().is_some_and(|(d, _)| brace_depth <= *d) {
            class_stack.pop();
        }
        let mut t = ln.raw.trim();
        if !in_block_comment && !t.is_empty() && !t.starts_with("//") && brace_depth <= 1 {
            for pfx in ["export ", "default ", "declare ", "abstract ", "async "] {
                if let Some(rest) = t.strip_prefix(pfx) {
                    t = rest.trim_start();
                }
            }
            let parsed = [
                ("function ", OutlineSymbolKind::Function),
                ("class ", OutlineSymbolKind::Class),
                ("interface ", OutlineSymbolKind::Interface),
                ("enum ", OutlineSymbolKind::Enum),
                ("type ", OutlineSymbolKind::TypeAlias),
            ]
            .into_iter()
            .find_map(|(kw, k)| {
                let rest = t.strip_prefix(kw)?;
                let nm: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                    .collect();
                (!nm.is_empty()).then_some((k, nm))
            })
            .or_else(|| {
                if brace_depth == 0
                    && let Some(rest) = t.strip_prefix("const ")
                    && t.contains("=>")
                {
                    let nm: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                        .collect();
                    return (!nm.is_empty()).then_some((OutlineSymbolKind::Function, nm));
                }
                if !class_stack.is_empty() && brace_depth == 1 {
                    let mut m = t;
                    for q in ["public ", "private ", "protected ", "static ", "async ", "readonly "] {
                        if let Some(r) = m.strip_prefix(q) {
                            m = r.trim_start();
                        }
                    }
                    if let Some((before_paren, _)) = m.split_once('(') {
                        let nm = before_paren.trim();
                        if !nm.is_empty()
                            && !matches!(nm, "if" | "for" | "while" | "switch" | "catch" | "return")
                            && nm.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
                        {
                            return Some((OutlineSymbolKind::Method, nm.to_string()));
                        }
                    }
                }
                None
            });

            if let Some((kind, name)) = parsed {
                let end_idx = find_brace_block_end(lines, idx, brace_depth);
                let parent = class_stack.last().map(|(_, c)| c.clone());
                let depth = class_stack.len();
                out.push(OutlineSymbol {
                    name: name.clone(),
                    kind,
                    signature: ln.raw.trim().trim_end_matches('{').trim().to_string(),
                    start_line: ln.line_no,
                    end_line: lines[end_idx].line_no,
                    start_byte: ln.start_byte,
                    end_byte: lines[end_idx].end_byte,
                    depth,
                    parent,
                });
                if matches!(kind, OutlineSymbolKind::Class | OutlineSymbolKind::Interface)
                    && ln.raw.contains('{')
                    && end_idx > idx
                {
                    class_stack.push((brace_depth, name));
                }
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_block_comment);
        brace_depth = (brace_depth + delta).max(0);
    }
    out
}

pub(super) fn extract_json_outline(lines: &[LineSlice<'_>]) -> Vec<OutlineSymbol> {
    let mut out = Vec::new();
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;

    for (idx, ln) in lines.iter().enumerate() {
        let t = ln.raw.trim_start();
        if !in_block_comment && (1..=2).contains(&brace_depth) && t.starts_with('"') {
            if let Some(q2) = t[1..].find('"') {
                let key = &t[1..1 + q2];
                let after = t[1 + q2 + 1..].trim_start();
                if after.starts_with(':') && !key.is_empty() {
                    let end_idx = if after.contains('{') || after.contains('[') {
                        find_brace_block_end(lines, idx, brace_depth)
                    } else {
                        idx
                    };
                    out.push(OutlineSymbol {
                        name: key.to_string(),
                        kind: OutlineSymbolKind::Key,
                        signature: format!("\"{key}\""),
                        start_line: ln.line_no,
                        end_line: lines[end_idx].line_no,
                        start_byte: ln.start_byte,
                        end_byte: lines[end_idx].end_byte,
                        depth: (brace_depth - 1) as usize,
                        parent: None,
                    });
                }
            }
        }
        let (delta, _) = scan_line_brace_delta(ln.raw, &mut in_block_comment);
        brace_depth = (brace_depth + delta).max(0);
    }
    out
}
