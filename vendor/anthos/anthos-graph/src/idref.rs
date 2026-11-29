//! Id-based references (`[[uuid]]`, `#[[uuid]]`) and read-time display resolution.

use crate::graph::Graph;
use crate::model::Eid;
use crate::parse::{self, Token};

const MAX_DISPLAY_DEPTH: usize = 10;

impl Graph {
    /// Returns an existing page or auto-creates one flagged `auto_created = true` (eligible for GC).
    /// Recognizes journal date titles (`Nov 5th, 2026`) and `a/b/c` namespaces automatically.
    pub(crate) fn page_auto(&mut self, title: &str) -> Option<Eid> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(e) = self.page_by_name(trimmed) {
            return Some(e);
        }
        if let Some(day) = crate::validate::parse_journal_title_day(trimmed) {
            return Some(self.journal(day));
        }
        self.create_page_raw(trimmed, false, true).ok()
    }

    /// Encode page/tag references in `text` as stable UUID references (`[[uuid]]`, `#[[uuid]]`).
    /// Respects code spans (via `parse::tokens`) and leaves existing UUID refs and block refs
    /// (`((uuid))`) intact.
    pub fn encode_id_refs(&mut self, text: &str) -> String {
        self.encode_id_refs_depth(text, 0)
    }

    fn encode_id_refs_depth(&mut self, text: &str, depth: usize) -> String {
        if depth >= MAX_DISPLAY_DEPTH {
            return text.to_string();
        }
        let mut toks = parse::tokens(text);
        if toks.is_empty() {
            return text.to_string();
        }
        toks.sort_by(|a, b| a.0.start.cmp(&b.0.start).then_with(|| b.0.len().cmp(&a.0.len())));

        // Process outer (top-level, non-overlapping) tokens left-to-right; recurse on page names
        // that contain nested `[[...]]` tokens.
        let mut out = String::with_capacity(text.len());
        let mut last = 0usize;
        for (span, tok) in toks {
            if span.start < last {
                continue;
            }
            let replacement = match tok {
                Token::Page(raw_name) => {
                    let resolved = self.encode_id_refs_depth(&raw_name, depth + 1);
                    let trimmed = resolved.trim();
                    if let Some(u) = parse::parse_uuid(trimmed) {
                        format!("[[{}]]", parse::format_uuid(u))
                    } else if let Some(eid) = self.page_auto(trimmed) {
                        match self.node(eid) {
                            Some(n) => format!("[[{}]]", parse::format_uuid(n.uuid)),
                            None => text[span.clone()].to_string(),
                        }
                    } else {
                        text[span.clone()].to_string()
                    }
                }
                Token::Tag(raw_name) => {
                    let resolved = self.encode_id_refs_depth(&raw_name, depth + 1);
                    let trimmed = resolved.trim();
                    if let Some(u) = parse::parse_uuid(trimmed) {
                        format!("#[[{}]]", parse::format_uuid(u))
                    } else if let Some(eid) = self.page_auto(trimmed) {
                        match self.node(eid) {
                            Some(n) => format!("#[[{}]]", parse::format_uuid(n.uuid)),
                            None => text[span.clone()].to_string(),
                        }
                    } else {
                        text[span.clone()].to_string()
                    }
                }
                Token::Block(_) => continue,
            };
            out.push_str(&text[last..span.start]);
            out.push_str(&replacement);
            last = span.end;
        }
        out.push_str(&text[last..]);
        out
    }

    /// Resolve stored `[[uuid]]` / `#[[uuid]]` tokens in `text` back to current titles
    /// recursively up to depth 10.
    pub fn resolve_display_text(&self, text: &str) -> String {
        self.resolve_display_depth(text, 0)
    }

    /// Resolve the display title for entity `eid`.
    pub fn display_title(&self, eid: Eid) -> String {
        let Some(node) = self.node(eid) else {
            return String::new();
        };
        if node.is_page() {
            return node.title.clone();
        }
        self.resolve_display_depth(&node.title, 0)
    }

    fn resolve_display_depth(&self, text: &str, depth: usize) -> String {
        if depth >= MAX_DISPLAY_DEPTH || (!text.contains("[[") && !text.contains("#[[")) {
            return text.to_string();
        }
        let mut toks = parse::tokens(text);
        if toks.is_empty() {
            return text.to_string();
        }
        toks.sort_by(|a, b| a.0.start.cmp(&b.0.start).then_with(|| b.0.len().cmp(&a.0.len())));
        let mut out = String::with_capacity(text.len());
        let mut last = 0usize;
        for (span, tok) in toks {
            if span.start < last {
                continue;
            }
            let (is_tag, raw_u) = match tok {
                Token::Page(s) => (false, parse::parse_uuid(s.trim())),
                Token::Tag(s) => (true, parse::parse_uuid(s.trim())),
                Token::Block(u) if text[span.clone()].starts_with("[[") => (false, Some(u)),
                Token::Block(_) => continue,
            };
            let Some(u) = raw_u else { continue };
            let Some(target_eid) = self.by_uuid(u) else { continue };
            let Some(target) = self.node(target_eid) else { continue };
            let label = if target.is_page() {
                target.title.clone()
            } else {
                self.resolve_display_depth(&target.title, depth + 1)
            };
            out.push_str(&text[last..span.start]);
            if is_tag {
                if label.contains(char::is_whitespace) || label.contains(']') {
                    out.push_str("#[[");
                    out.push_str(&label);
                    out.push_str("]]");
                } else {
                    out.push('#');
                    out.push_str(&label);
                }
            } else {
                out.push_str("[[");
                out.push_str(&label);
                out.push_str("]]");
            }
            last = span.end;
        }
        out.push_str(&text[last..]);
        out
    }
}
