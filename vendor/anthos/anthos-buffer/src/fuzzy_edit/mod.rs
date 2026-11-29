//! Ambiguity-Safe Fuzzy `EditSession` & `Reindenter` (`anthos-buffer::fuzzy_edit`).
//!
//! Absorbs Zed's two-phase edit resolution (`crates/agent/src/tools/edit_session/`):
//! 1. **Zero-allocation KMP exact scan** over `BufferSnapshot` chunks (`MAX_EXACT_MATCHES = 2`),
//!    strictly rejecting ambiguous exact matches unless disambiguated by `line_hint`.
//! 2. **Line-level DP fuzzy alignment** (`REPLACEMENT_COST = 1`, `INSERTION_COST = 3`,
//!    `DELETION_COST = 10`, `matched_ratio >= 0.80`) paired with [`reindent_replacement`] so
//!    2-space, 4-space, or tab indentation drift in LLM tool calls lands cleanly without
//!    corrupting surrounding indentation.

mod matcher;
mod reindent;
#[cfg(test)]
mod tests;

use std::ops::{Range, RangeInclusive};

use crate::code_buffer::{Anchor, CodeBuffer, EditMatchError, LineEnding};

pub use matcher::find_exact_matches;
pub use reindent::{compute_indent_delta, reindent_replacement, IndentDelta, LineIndent};

use matcher::{resolve_unique_match, ResolvedMatch};

/// Detailed metadata returned by [`CodeBuffer::replace_unique_fuzzy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyEditOutcome {
    /// Bias-aware Lamport [`Anchor`] span covering the newly inserted replacement text.
    pub anchor_range: Range<Anchor>,
    /// 1-based inclusive line span matched in the pre-edit snapshot.
    pub matched_lines: RangeInclusive<u32>,
    /// `true` when line-level fuzzy alignment was used because exact KMP found 0 matches.
    pub used_fuzzy: bool,
    /// `true` when `Reindenter` adjusted leading indentation on `new_text`.
    pub reindented: bool,
}

/// Resolves `old_text` uniquely (exact KMP first, then ambiguity-safe DP fuzzy line alignment)
/// and applies `new_text` (automatically reindented on fuzzy matches) in a single undoable
/// transaction.
pub fn apply_fuzzy_edit(
    buffer: &mut CodeBuffer,
    old_text: &str,
    new_text: &str,
    line_hint: Option<u32>,
) -> Result<FuzzyEditOutcome, EditMatchError> {
    let mut needle = old_text.to_string();
    LineEnding::normalize(&mut needle);
    if needle.is_empty() {
        return Err(EditMatchError::EmptyTarget);
    }

    let mut replacement = new_text.to_string();
    LineEnding::normalize(&mut replacement);

    let resolved = {
        let snap = buffer.raw().snapshot();
        resolve_unique_match(snap, &needle, line_hint)?
    };

    let (byte_range, final_replacement, used_fuzzy, reindented) = match resolved {
        ResolvedMatch::Exact(range) => (range, replacement, false, false),
        ResolvedMatch::Fuzzy {
            byte_range,
            line_pairs,
        } => {
            let (shifted, did_shift) = {
                let snap = buffer.raw().snapshot();
                reindent_replacement(snap, &needle, &replacement, &line_pairs)
            };
            (byte_range, shifted, true, did_shift)
        }
    };

    let matched_lines = {
        let snap = buffer.raw().snapshot();
        let start_row = snap.offset_to_point(byte_range.start).row + 1;
        let end_probe = if byte_range.end > byte_range.start
            && final_replacement.ends_with('\n')
            && snap
                .text_for_range(byte_range.end.saturating_sub(1)..byte_range.end)
                .any(|c| c == "\n")
        {
            byte_range.end - 1
        } else {
            byte_range.end
        };
        let end_row = snap.offset_to_point(end_probe).row + 1;
        start_row..=end_row.max(start_row)
    };

    let start_offset = byte_range.start;
    let new_len = final_replacement.len();
    buffer.edit_transactional([(byte_range, final_replacement)]);

    let start_anchor = buffer.raw().anchor_before(start_offset);
    let end_anchor = buffer.raw().anchor_after(start_offset + new_len);

    Ok(FuzzyEditOutcome {
        anchor_range: start_anchor..end_anchor,
        matched_lines,
        used_fuzzy,
        reindented,
    })
}
