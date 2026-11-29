//! Token-by-Token Incremental JSON Tool Argument Parser & Live [`StreamingEditSession`]
//! (`anthos_buffer::streaming_edit`).
//!
//! Modeled on Zed's `edit_session` (`StreamingParser` + `StreamingFuzzyMatcher` + `StreamingDiff`):
//! parses partial `edit` / `write` JSON tool-call deltas **while tokens are still streaming** from
//! the LLM, incrementally resolving fuzzy target spans and emitting live [`CharOperation`] diffs.

use std::ops::Range;

use crate::code_buffer::{CharOperation, CodeBuffer, OffsetRangeExt, StreamingDiff};
use crate::fuzzy_edit::apply_fuzzy_edit;

/// Extracted fields from an in-flight `edit` / `edit_file` / `write` / `write_file` JSON stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartialEditState {
    pub path: Option<String>,
    pub target: Option<String>,
    pub target_complete: bool,
    pub replacement: Option<String>,
    pub replacement_complete: bool,
    pub content: Option<String>,
    pub content_complete: bool,
    pub line_hint: Option<u32>,
    pub json_complete: bool,
}

/// Incremental, chunk-boundary-safe JSON object extractor for streaming tool arguments.
#[derive(Clone, Debug, Default)]
pub struct StreamingEditParser {
    raw_accum: String,
}

impl StreamingEditParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn raw_json(&self) -> &str {
        &self.raw_accum
    }

    /// Appends a raw token delta (even 1 byte mid-escape) and returns the latest partial state.
    pub fn feed(&mut self, delta: &str) -> PartialEditState {
        self.raw_accum.push_str(delta);
        parse_partial_edit_json(&self.raw_accum)
    }
}

/// Scans an incomplete JSON object string without failing on truncated strings or trailing escapes.
pub fn parse_partial_edit_json(raw: &str) -> PartialEditState {
    let mut state = PartialEditState::default();
    let trimmed = raw.trim_start();
    if !trimmed.starts_with('{') {
        return state;
    }

    let bytes = trimmed.as_bytes();
    let mut idx = 1usize;
    let mut brace_depth = 1i32;

    while idx < bytes.len() {
        idx = skip_ws_and_commas(trimmed, idx);
        if idx >= bytes.len() {
            break;
        }
        if bytes[idx] == b'}' {
            brace_depth -= 1;
            if brace_depth == 0 {
                state.json_complete = true;
            }
            break;
        }
        if bytes[idx] != b'"' {
            idx += trimmed[idx..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let (key, next_idx, key_closed) = scan_partial_json_string(trimmed, idx + 1);
        idx = next_idx;
        if !key_closed {
            break;
        }
        idx = skip_ws(trimmed, idx);
        if idx >= bytes.len() || bytes[idx] != b':' {
            break;
        }
        idx = skip_ws(trimmed, idx + 1);
        if idx >= bytes.len() {
            break;
        }

        if bytes[idx] == b'"' {
            let (val, val_end, closed) = scan_partial_json_string(trimmed, idx + 1);
            idx = val_end;
            match key.as_str() {
                "path" | "file" => state.path = Some(val),
                "target" | "old_text" => {
                    state.target = Some(val);
                    state.target_complete = closed;
                }
                "replacement" | "new_text" => {
                    state.replacement = Some(val);
                    state.replacement_complete = closed;
                }
                "content" => {
                    state.content = Some(val);
                    state.content_complete = closed;
                }
                _ => {}
            }
            if !closed {
                break;
            }
        } else if bytes[idx].is_ascii_digit() {
            let start_num = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            if matches!(key.as_str(), "line_hint" | "start_line" | "line")
                && let Ok(n) = trimmed[start_num..idx].parse::<u32>()
            {
                state.line_hint = Some(n);
            }
        } else {
            idx = skip_nested_json_value(trimmed, idx);
        }
    }
    state
}

fn skip_ws(s: &str, mut idx: usize) -> usize {
    let b = s.as_bytes();
    while idx < b.len() && b[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn skip_ws_and_commas(s: &str, mut idx: usize) -> usize {
    let b = s.as_bytes();
    while idx < b.len() && (b[idx].is_ascii_whitespace() || b[idx] == b',') {
        idx += 1;
    }
    idx
}

fn skip_nested_json_value(s: &str, mut idx: usize) -> usize {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    while idx < b.len() {
        let c = b[idx];
        if in_str {
            if c == b'"' && !esc {
                in_str = false;
            }
            esc = c == b'\\' && !esc;
            idx += 1;
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    return idx;
                }
                depth -= 1;
                if depth == 0 {
                    return idx + 1;
                }
            }
            b',' if depth == 0 => return idx,
            _ => {}
        }
        idx += 1;
    }
    idx
}

/// Decodes a JSON string starting right after the opening `"`, tolerating incomplete trailing escapes.
fn scan_partial_json_string(s: &str, mut idx: usize) -> (String, usize, bool) {
    let mut out = String::new();
    let bytes = s.as_bytes();
    while idx < bytes.len() {
        let b = bytes[idx];
        if b == b'"' {
            return (out, idx + 1, true);
        }
        if b == b'\\' {
            if idx + 1 >= bytes.len() {
                // Incomplete escape at end of stream — wait for next token chunk without emitting `\`.
                return (out, bytes.len(), false);
            }
            let esc = bytes[idx + 1];
            match esc {
                b'n' => {
                    out.push('\n');
                    idx += 2;
                }
                b'r' => {
                    out.push('\r');
                    idx += 2;
                }
                b't' => {
                    out.push('\t');
                    idx += 2;
                }
                b'"' => {
                    out.push('"');
                    idx += 2;
                }
                b'\\' => {
                    out.push('\\');
                    idx += 2;
                }
                b'/' => {
                    out.push('/');
                    idx += 2;
                }
                b'u' => {
                    if idx + 6 > bytes.len() {
                        return (out, bytes.len(), false);
                    }
                    if let Ok(hex) = u32::from_str_radix(&s[idx + 2..idx + 6], 16)
                        && let Some(ch) = char::from_u32(hex)
                    {
                        out.push(ch);
                    }
                    idx += 6;
                }
                other => {
                    out.push(other as char);
                    idx += 2;
                }
            }
        } else {
            let ch = s[idx..].chars().next().unwrap_or(' ');
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    (out, bytes.len(), false)
}

/// Live preview update emitted by [`StreamingEditSession::feed_token_delta`].
#[derive(Clone, Debug)]
pub struct StreamingEditPreview {
    pub path: Option<String>,
    pub preview_text: String,
    pub matched_old_range: Option<Range<usize>>,
    pub new_edit_range: Option<Range<usize>>,
    pub char_ops: Vec<CharOperation>,
    pub is_complete: bool,
}

/// Stateful streaming edit session driving [`StreamingEditParser`], [`apply_fuzzy_edit`],
/// and [`StreamingDiff`] incrementally as LLM tool-call tokens arrive.
pub struct StreamingEditSession {
    base_text: String,
    parser: StreamingEditParser,
    write_differ: Option<StreamingDiff>,
    streamed_write_len: usize,
    resolved_target_range: Option<Range<usize>>,
    span_differ: Option<StreamingDiff>,
    streamed_repl_len: usize,
}

impl StreamingEditSession {
    pub fn new(base_text: impl Into<String>) -> Self {
        Self {
            base_text: base_text.into(),
            parser: StreamingEditParser::new(),
            write_differ: None,
            streamed_write_len: 0,
            resolved_target_range: None,
            span_differ: None,
            streamed_repl_len: 0,
        }
    }

    pub fn base_text(&self) -> &str {
        &self.base_text
    }

    /// Feeds a raw JSON token chunk and returns a live [`StreamingEditPreview`] when actionable.
    pub fn feed_token_delta(&mut self, token_delta: &str) -> Option<StreamingEditPreview> {
        let state = self.parser.feed(token_delta);

        // Mode A: Streaming `write` (`content` field)
        if let Some(content) = &state.content {
            let differ = self
                .write_differ
                .get_or_insert_with(|| StreamingDiff::new(self.base_text.clone()));
            let new_tail = content.get(self.streamed_write_len..).unwrap_or("");
            let mut ops = if !new_tail.is_empty() {
                self.streamed_write_len = content.len();
                differ.push_new(new_tail)
            } else {
                Vec::new()
            };
            if state.content_complete
                && let Some(done_differ) = self.write_differ.take()
            {
                ops.extend(done_differ.finish());
            }
            return Some(StreamingEditPreview {
                path: state.path,
                preview_text: content.clone(),
                matched_old_range: Some(0..self.base_text.len()),
                new_edit_range: Some(0..content.len()),
                char_ops: ops,
                is_complete: state.json_complete || state.content_complete,
            });
        }

        // Mode B: Streaming `edit` (`target` complete + partial or complete `replacement`)
        let target = state.target.as_deref()?;
        if !state.target_complete || target.is_empty() {
            return None;
        }
        let replacement = state.replacement.as_deref()?;

        let mut scratch = CodeBuffer::new(self.base_text.clone());
        let old_snap = scratch.snapshot();
        let outcome = apply_fuzzy_edit(&mut scratch, target, replacement, state.line_hint).ok()?;
        let new_snap = scratch.snapshot();
        let old_byte_range = outcome.anchor_range.to_offset(&old_snap);
        let new_byte_range = outcome.anchor_range.to_offset(&new_snap);
        let preview_text = new_snap.text();

        if self.resolved_target_range.is_none() {
            self.resolved_target_range = Some(old_byte_range.clone());
            let old_span = self
                .base_text
                .get(old_byte_range.clone())
                .unwrap_or("")
                .to_string();
            self.span_differ = Some(StreamingDiff::new(old_span));
        }

        let mut ops = Vec::new();
        if let Some(differ) = &mut self.span_differ
            && let Some(repl_tail) = replacement.get(self.streamed_repl_len..)
            && !repl_tail.is_empty()
        {
            self.streamed_repl_len = replacement.len();
            ops.extend(differ.push_new(repl_tail));
        }
        if state.replacement_complete
            && let Some(done_differ) = self.span_differ.take()
        {
            ops.extend(done_differ.finish());
        }

        Some(StreamingEditPreview {
            path: state.path,
            preview_text,
            matched_old_range: Some(old_byte_range),
            new_edit_range: Some(new_byte_range),
            char_ops: ops,
            is_complete: state.json_complete || state.replacement_complete,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_edit_session_parses_mid_escape_chunks_and_emits_live_diffs() {
        let base = "pub fn compute() -> i32 {\n    let val = 10;\n    val\n}\n";
        let full_json = r#"{"path":"src/lib.rs","target":"    let val = 10;\n    val","replacement":"    let val = 42;\n    val * 2","line_hint":2}"#;

        let mut session = StreamingEditSession::new(base);
        let mut last_preview = None;
        let mut total_ops = 0usize;

        // Stream in tiny 3-byte chunks (splitting `\n` and quotes across boundaries!)
        for chunk in full_json.as_bytes().chunks(3) {
            let delta = std::str::from_utf8(chunk).unwrap();
            if let Some(prev) = session.feed_token_delta(delta) {
                total_ops += prev.char_ops.len();
                last_preview = Some(prev);
            }
        }

        let fin = last_preview.expect("streaming edit preview produced");
        assert!(fin.is_complete);
        assert_eq!(fin.path.as_deref(), Some("src/lib.rs"));
        assert!(total_ops > 0, "expected incremental CharOperations from StreamingDiff");
        assert_eq!(
            fin.preview_text,
            "pub fn compute() -> i32 {\n    let val = 42;\n    val * 2\n}\n"
        );
    }
}
