//! Incremental `Anchor`-Interpolated `SyntaxMap` (`anthos_syntax::syntax_map`).
//!
//! Modeled on Zed's `SyntaxMap`: stores lexical highlight spans as bias-aware [`Anchor`] pairs
//! bound to [`BufferSnapshot`] so keystrokes synchronously interpolate shifted highlight ranges at
//! 240Hz in `O(log N + K_visible)` time before background incremental reparsing completes.

use std::ops::Range;

use anthos_buffer::{Anchor, Bias, BufferSnapshot, Point, ToOffset};
use anthos_core::SyntaxTheme;
use gpui::HighlightStyle;

use crate::cst::{
    enclosing_nodes_at_offset, expand_selection_range, extract_injections, shrink_selection_range,
    tokenize_with_injections, EditDelta, LanguageInjection, SyntaxNodeSpan, SyntaxTree,
};
use crate::outline::{extract_symbol_outline, OutlineSymbol};
use crate::{tokenize, SyntaxLang, TokenKind};

/// Thread-safe (`Send + Sync + Clone`) incremental syntax, lossless CST, injection, & symbol map
/// bound to a `CodeBuffer`.
#[derive(Clone, Debug)]
pub struct SyntaxMap {
    lang: SyntaxLang,
    version: clock::Global,
    cst: SyntaxTree,
    injections: Vec<LanguageInjection>,
    anchored_tokens: Vec<(Anchor, Anchor, TokenKind)>,
    symbols: Vec<OutlineSymbol>,
    incremental_reparses: u64,
    full_reparses: u64,
}

fn contains_multiline_delimiter(text: &str) -> bool {
    text.contains("/*")
        || text.contains("*/")
        || text.contains("\"\"\"")
        || text.contains("'''")
        || text.contains("```")
        || text.contains("~~~")
        || text.contains("r#")
        || text.contains("r\"")
}

fn anchor_spans(
    snapshot: &BufferSnapshot,
    base_offset: usize,
    spans: Vec<(Range<usize>, TokenKind)>,
) -> Vec<(Anchor, Anchor, TokenKind)> {
    let mut out = Vec::with_capacity(spans.len());
    for (r, kind) in spans {
        if r.start < r.end {
            let s = snapshot.anchor_after(base_offset + r.start);
            let e = snapshot.anchor_before(base_offset + r.end);
            out.push((s, e, kind));
        }
    }
    out
}

impl SyntaxMap {
    /// Builds an initial [`SyntaxMap`] from `snapshot` and `lang` (safe to construct on a background thread).
    pub fn new(snapshot: &BufferSnapshot, lang: SyntaxLang) -> Self {
        let full_text = snapshot.text();
        let cst = SyntaxTree::parse(&full_text, lang);
        let injections = extract_injections(&full_text, lang);
        let spans = tokenize_with_injections(&full_text, lang);
        let anchored_tokens = anchor_spans(snapshot, 0, spans);
        let symbols = extract_symbol_outline(&full_text, lang);
        Self {
            lang,
            version: snapshot.version().clone(),
            cst,
            injections,
            anchored_tokens,
            symbols,
            incremental_reparses: 0,
            full_reparses: 1,
        }
    }

    pub fn lang(&self) -> SyntaxLang {
        self.lang
    }

    pub fn version(&self) -> &clock::Global {
        &self.version
    }

    pub fn cst(&self) -> &SyntaxTree {
        &self.cst
    }

    pub fn injections(&self) -> &[LanguageInjection] {
        &self.injections
    }

    pub fn enclosing_nodes(&self, byte_offset: usize) -> Vec<SyntaxNodeSpan> {
        enclosing_nodes_at_offset(&self.cst, byte_offset)
    }

    pub fn expand_selection(&self, current: Range<usize>) -> Range<usize> {
        expand_selection_range(&self.cst, current)
    }

    pub fn shrink_selection(&self, current: Range<usize>, cursor_offset: usize) -> Range<usize> {
        shrink_selection_range(&self.cst, current, cursor_offset)
    }

    pub fn symbols(&self) -> &[OutlineSymbol] {
        &self.symbols
    }

    pub fn token_count(&self) -> usize {
        self.anchored_tokens.len()
    }

    pub fn incremental_reparse_count(&self) -> u64 {
        self.incremental_reparses
    }

    pub fn full_reparse_count(&self) -> u64 {
        self.full_reparses
    }

    /// Switches language and performs a clean reparse against `snapshot`.
    pub fn set_lang(&mut self, lang: SyntaxLang, snapshot: &BufferSnapshot) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.full_reparse(snapshot);
    }

    fn full_reparse(&mut self, snapshot: &BufferSnapshot) {
        let full_text = snapshot.text();
        self.cst = SyntaxTree::parse(&full_text, self.lang);
        self.injections = extract_injections(&full_text, self.lang);
        let spans = tokenize_with_injections(&full_text, self.lang);
        self.anchored_tokens = anchor_spans(snapshot, 0, spans);
        self.symbols = extract_symbol_outline(&full_text, self.lang);
        self.version = snapshot.version().clone();
        self.full_reparses += 1;
    }

    /// Incrementally updates anchored tokens and structural symbols for `snapshot`.
    /// Returns `true` if `snapshot` had newer edits than `self.version`.
    pub fn reparse(&mut self, snapshot: &BufferSnapshot) -> bool {
        if !snapshot.version().changed_since(&self.version) && self.version == *snapshot.version() {
            return false;
        }

        let edits: Vec<_> = snapshot.edits_since::<usize>(&self.version).collect();
        let total_rows = snapshot.row_count();
        if edits.is_empty() || total_rows < 16 {
            self.full_reparse(snapshot);
            return true;
        }

        let first_new = edits.first().map_or(0, |e| e.new.start);
        let last_new = edits.last().map_or(snapshot.len(), |e| e.new.end);
        let dirty_bytes = last_new.saturating_sub(first_new);
        if dirty_bytes > snapshot.len() / 2 {
            self.full_reparse(snapshot);
            return true;
        }

        let start_row = snapshot
            .offset_to_point(snapshot.clip_offset(first_new.min(snapshot.len()), Bias::Left))
            .row
            .saturating_sub(2);
        let end_row = (snapshot
            .offset_to_point(snapshot.clip_offset(last_new.min(snapshot.len()), Bias::Right))
            .row
            + 2)
        .min(total_rows.saturating_sub(1));

        let win_start = snapshot.point_to_offset(Point::new(start_row, 0));
        let win_end = snapshot.point_to_offset(Point::new(end_row, snapshot.line_len(end_row)));
        let win_text: String = snapshot.text_for_range(win_start..win_end).collect();

        if contains_multiline_delimiter(&win_text) {
            self.full_reparse(snapshot);
            return true;
        }

        let sp_start = self
            .anchored_tokens
            .partition_point(|(_, end_a, _)| end_a.to_offset(snapshot) <= win_start);
        let sp_end = self
            .anchored_tokens
            .partition_point(|(start_a, _, _)| start_a.to_offset(snapshot) < win_end);

        // If an existing multi-line token straddles the window boundary, fall back cleanly.
        let straddles_left = sp_start < self.anchored_tokens.len()
            && self.anchored_tokens[sp_start].0.to_offset(snapshot) < win_start;
        let straddles_right = sp_end > 0
            && sp_end <= self.anchored_tokens.len()
            && self.anchored_tokens[sp_end - 1].1.to_offset(snapshot) > win_end;
        if straddles_left || straddles_right || sp_start > sp_end {
            self.full_reparse(snapshot);
            return true;
        }

        let win_spans = tokenize(&win_text, self.lang);
        let win_anchored = anchor_spans(snapshot, win_start, win_spans);
        self.anchored_tokens
            .splice(sp_start..sp_end, win_anchored);
        let full_text = snapshot.text();
        let delta = EditDelta {
            start_byte: edits.first().map_or(0, |e| e.old.start),
            old_end_byte: edits.last().map_or(0, |e| e.old.end),
            new_end_byte: edits.last().map_or(full_text.len(), |e| e.new.end),
        };
        self.cst = self.cst.reparse_incremental(&full_text, delta);
        self.injections = extract_injections(&full_text, self.lang);
        self.symbols = extract_symbol_outline(&full_text, self.lang);
        self.version = snapshot.version().clone();
        self.incremental_reparses += 1;
        true
    }

    /// Synchronously interpolates `(Range<usize>, TokenKind)` relative to `byte_range.start`
    /// in `O(log N + K_visible)` time — even if `snapshot` contains unparsed edits!
    pub fn interpolate_tokens_in_range(
        &self,
        snapshot: &BufferSnapshot,
        byte_range: Range<usize>,
    ) -> Vec<(Range<usize>, TokenKind)> {
        if byte_range.start >= byte_range.end || self.anchored_tokens.is_empty() {
            return Vec::new();
        }
        let idx = self
            .anchored_tokens
            .partition_point(|(_, end_a, _)| end_a.to_offset(snapshot) <= byte_range.start);

        let mut out = Vec::new();
        let mut prev_rel_end = 0usize;
        for (start_a, end_a, kind) in &self.anchored_tokens[idx..] {
            let abs_s = start_a.to_offset(snapshot);
            if abs_s >= byte_range.end {
                break;
            }
            let abs_e = end_a.to_offset(snapshot);
            let clamped_s = abs_s.max(byte_range.start);
            let clamped_e = abs_e.min(byte_range.end);
            if clamped_e > clamped_s {
                let rel_s = (clamped_s - byte_range.start).max(prev_rel_end);
                let rel_e = clamped_e - byte_range.start;
                if rel_e > rel_s {
                    out.push((rel_s..rel_e, *kind));
                    prev_rel_end = rel_e;
                }
            }
        }
        out
    }

    /// Synchronously interpolates GPUI [`HighlightStyle`] ranges relative to `byte_range.start`.
    pub fn interpolate_highlights_in_range(
        &self,
        snapshot: &BufferSnapshot,
        byte_range: Range<usize>,
        palette: &SyntaxTheme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.interpolate_tokens_in_range(snapshot, byte_range)
            .into_iter()
            .map(|(r, k)| (r, k.to_style(palette)))
            .collect()
    }
}
