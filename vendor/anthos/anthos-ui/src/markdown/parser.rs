/// Individual list item kind inside [`MarkdownBlock::List`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownListKind {
    Bullet,
    Numbered(usize),
    Task(bool),
}

/// Block-level AST node produced by [`parse_markdown_document`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Callout { kind: String, body: String },
    Blockquote(String),
    Code { lang: String, source: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    List(Vec<(MarkdownListKind, String)>),
    Rule,
}

fn parse_list_marker(trimmed: &str) -> Option<(MarkdownListKind, &str)> {
    if let Some(rest) = trimmed
        .strip_prefix("- [x] ")
        .or_else(|| trimmed.strip_prefix("- [X] "))
        .or_else(|| trimmed.strip_prefix("* [x] "))
        .or_else(|| trimmed.strip_prefix("* [X] "))
    {
        return Some((MarkdownListKind::Task(true), rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- [ ] ")
        .or_else(|| trimmed.strip_prefix("* [ ] "))
    {
        return Some((MarkdownListKind::Task(false), rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some((MarkdownListKind::Bullet, rest.trim()));
    }
    let digits_end = trimmed
        .as_bytes()
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits_end > 0
        && digits_end <= 4
        && let Some(after_dot) = trimmed[digits_end..].strip_prefix(". ")
        && let Ok(num) = trimmed[..digits_end].parse::<usize>()
    {
        return Some((MarkdownListKind::Numbered(num), after_dot.trim()));
    }
    None
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    matches!(trimmed, "---" | "***" | "___" | "- - -" | "* * *")
}

/// Streaming-safe block parser for CommonMark + GFM documents.
pub fn parse_markdown_document(src: &str) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = src
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code blocks (streaming-safe: renders unclosed trailing fence cleanly)
        if let Some(after_ticks) = trimmed.strip_prefix("```") {
            let lang = after_ticks.trim().to_string();
            i += 1;
            let mut buf = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                buf.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(MarkdownBlock::Code {
                lang,
                source: buf.join("\n"),
            });
            continue;
        }

        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::Rule);
            i += 1;
            continue;
        }

        // Headings (# .. ####)
        if let Some((lvl, rest)) = trimmed
            .strip_prefix("#### ")
            .map(|r| (4u8, r))
            .or_else(|| trimmed.strip_prefix("### ").map(|r| (3u8, r)))
            .or_else(|| trimmed.strip_prefix("## ").map(|r| (2u8, r)))
            .or_else(|| trimmed.strip_prefix("# ").map(|r| (1u8, r)))
        {
            blocks.push(MarkdownBlock::Heading {
                level: lvl,
                text: rest.trim().to_string(),
            });
            i += 1;
            continue;
        }

        // GitHub Alert Callout (> [!NOTE], > [!IMPORTANT], etc.)
        if let Some(after_alert) = trimmed.strip_prefix("> [!")
            && let Some(close_br) = after_alert.find(']')
        {
            let kind = after_alert[..close_br].trim().to_ascii_uppercase();
            let trailing_same_line = after_alert[close_br + 1..].trim();
            i += 1;
            let mut body_parts = Vec::new();
            if !trailing_same_line.is_empty() {
                body_parts.push(trailing_same_line);
            }
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let q = lines[i].trim_start().trim_start_matches('>').trim();
                if !q.is_empty() {
                    body_parts.push(q);
                }
                i += 1;
            }
            blocks.push(MarkdownBlock::Callout {
                kind,
                body: body_parts.join(" "),
            });
            continue;
        }

        // Standard Blockquote
        if trimmed.starts_with("> ") || trimmed == ">" {
            let mut quote_parts = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if qt.starts_with("> [!") {
                    break;
                }
                if qt.starts_with('>') {
                    let clean = qt.trim_start_matches('>').trim();
                    if !clean.is_empty() {
                        quote_parts.push(clean);
                    }
                    i += 1;
                } else {
                    break;
                }
            }
            if !quote_parts.is_empty() {
                blocks.push(MarkdownBlock::Blockquote(quote_parts.join(" ")));
            }
            continue;
        }

        // GFM Table
        if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() > 2 {
            let split_cells = |row: &str| -> Vec<String> {
                row.trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|c| c.trim().to_string())
                    .collect()
            };
            let headers = split_cells(trimmed);
            i += 1;
            if i < lines.len() && lines[i].contains("---") {
                i += 1;
            }
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.starts_with('|') && rt.ends_with('|') {
                    rows.push(split_cells(rt));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::Table { headers, rows });
            continue;
        }

        // Bullet, Numbered, and Task Lists
        if parse_list_marker(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some((kind, text)) = parse_list_marker(lt) {
                    items.push((kind, text.to_string()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::List(items));
            continue;
        }

        // Paragraph (coalesces consecutive prose lines)
        let mut para = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let nxt = lines[i].trim();
            if nxt.is_empty()
                || nxt.starts_with('#')
                || nxt.starts_with("```")
                || nxt.starts_with('>')
                || (nxt.starts_with('|') && nxt.ends_with('|'))
                || is_horizontal_rule(nxt)
                || parse_list_marker(nxt).is_some()
            {
                break;
            }
            para.push(nxt);
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph(para.join(" ")));
    }

    blocks
}
