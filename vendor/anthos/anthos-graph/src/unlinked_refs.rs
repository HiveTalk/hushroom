//! Whole-word unlinked reference scanner and one-click `[[Page]]` linker
//! (`src/main/frontend/handler/search.cljs` / Logseq Unlinked References).

use std::cmp::Reverse;

use crate::graph::Graph;
use crate::model::Eid;
use crate::parse;

/// Non-linked text occurrence of a page's title or alias inside another page's block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnlinkedHit {
    pub block_eid: Eid,
    pub page_eid: Eid,
    pub page_title: String,
    pub byte_spans: Vec<(usize, usize)>,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn excluded_byte_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> =
        parse::tokens(text).into_iter().map(|(span, _)| (span.start, span.end)).collect();
    for scheme in ["http://", "https://"] {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(scheme) {
            let start = search_from + rel;
            let end_rel = text[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']'))
                .unwrap_or(text.len() - start);
            ranges.push((start, start + end_rel));
            search_from = start + end_rel.max(scheme.len());
        }
    }
    ranges
}

fn match_case_insensitive_at(haystack: &str, needle: &str) -> Option<usize> {
    let mut h_chars = haystack.char_indices();
    for nc in needle.chars() {
        let (_, hc) = h_chars.next()?;
        if hc != nc && !hc.to_lowercase().eq(nc.to_lowercase()) {
            return None;
        }
    }
    Some(h_chars.next().map_or(haystack.len(), |(idx, _)| idx))
}

fn find_unlinked_spans(text: &str, needles: &[String]) -> Vec<(usize, usize)> {
    if text.is_empty() || needles.is_empty() {
        return Vec::new();
    }
    let excluded = excluded_byte_ranges(text);
    let mut spans = Vec::new();
    let mut skip_until = 0usize;
    let mut prev_char: Option<char> = None;
    for (byte, ch) in text.char_indices() {
        if byte < skip_until {
            prev_char = Some(ch);
            continue;
        }
        if prev_char.is_some_and(is_word_char)
            || excluded.iter().any(|&(s, e)| byte >= s && byte < e)
        {
            prev_char = Some(ch);
            continue;
        }
        let mut matched: Option<(usize, usize)> = None;
        for needle in needles {
            if let Some(len) = match_case_insensitive_at(&text[byte..], needle) {
                let end = byte + len;
                let next_ok = text[end..].chars().next().is_none_or(|c| !is_word_char(c));
                let overlaps_ex = excluded.iter().any(|&(s, e)| s < end && byte < e);
                if next_ok && !overlaps_ex {
                    matched = Some((byte, end));
                    break;
                }
            }
        }
        if let Some((s, e)) = matched {
            spans.push((s, e));
            skip_until = e;
        }
        prev_char = Some(ch);
    }
    spans
}

impl Graph {
    fn unlinked_needles(&self, page_eid: Eid) -> Option<(String, Vec<String>)> {
        let pn = self.node(page_eid).filter(|n| n.is_page() && !self.is_recycled(page_eid))?;
        let mut needles = Vec::new();
        for &eid in std::iter::once(&page_eid).chain(self.aliases_of(page_eid).iter()) {
            if let Some(n) = self.node(eid).filter(|_n| !self.is_recycled(eid)) {
                let t = n.title.trim();
                if t.chars().count() >= 2
                    && !needles.iter().any(|existing: &String| existing.eq_ignore_ascii_case(t))
                {
                    needles.push(t.to_string());
                }
            }
        }
        needles.sort_by_key(|s| Reverse(s.chars().count()));
        Some((pn.title.clone(), needles))
    }

    /// Scans non-recycled blocks outside `page_eid` that do not yet link `page_eid` for
    /// whole-word occurrences of `page_eid`'s title or aliases outside `[[...]]` / `((...))`.
    pub fn unlinked_references(&self, page_eid: Eid, limit: usize) -> Vec<UnlinkedHit> {
        if limit == 0 {
            return Vec::new();
        }
        let Some((_, needles)) = self.unlinked_needles(page_eid) else {
            return Vec::new();
        };
        if needles.is_empty() {
            return Vec::new();
        }
        let target_set = self.alias_set(page_eid);
        let mut hits = Vec::new();
        for blk in self.blocks() {
            let Some(bn) = self.node(blk) else { continue };
            let Some(src_page) = bn.page else { continue };
            if target_set.contains(&src_page)
                || bn.link_targets().iter().any(|t| target_set.contains(t))
            {
                continue;
            }
            let spans = find_unlinked_spans(&bn.title, &needles);
            if !spans.is_empty() {
                hits.push(UnlinkedHit {
                    block_eid: blk,
                    page_eid: src_page,
                    page_title: self.display_title(src_page),
                    byte_spans: spans,
                });
                if hits.len() >= limit {
                    break;
                }
            }
        }
        hits
    }

    /// Converts every unlinked text match of `page_eid` (or its aliases) in `block_eid` into `[[page_title]]`.
    pub fn link_unlinked_reference(&mut self, block_eid: Eid, page_eid: Eid) -> bool {
        if self.is_recycled(block_eid) || self.node(block_eid).is_none_or(|n| n.is_page()) {
            return false;
        }
        let Some((page_title, needles)) = self.unlinked_needles(page_eid) else {
            return false;
        };
        let Some(raw) = self.node(block_eid).map(|n| n.title.clone()) else {
            return false;
        };
        let spans = find_unlinked_spans(&raw, &needles);
        if spans.is_empty() {
            return false;
        }
        let mut out = String::with_capacity(raw.len() + spans.len() * (page_title.len() + 4));
        let mut cursor = 0usize;
        for (start, end) in spans {
            out.push_str(&raw[cursor..start]);
            out.push_str("[[");
            out.push_str(&page_title);
            out.push_str("]]");
            cursor = end;
        }
        out.push_str(&raw[cursor..]);
        self.save_block(block_eid, &out)
    }
}
