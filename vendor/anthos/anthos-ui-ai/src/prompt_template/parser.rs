use super::model::TemplateSegment;

#[inline]
fn is_valid_variable_name(candidate: &str) -> bool {
    let mut chars = candidate.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// Parse `template` into ordered [`TemplateSegment`] slices, gracefully handling nested,
/// triple-brace (`{{{var}}}`), unclosed, empty, or malformed brace sequences.
pub fn parse_template_segments(template: &str) -> Vec<TemplateSegment> {
    let mut segments: Vec<TemplateSegment> = Vec::new();
    let push_literal = |segs: &mut Vec<TemplateSegment>, text: &str| {
        if text.is_empty() {
            return;
        }
        if let Some(TemplateSegment::Literal(prev)) = segs.last_mut() {
            prev.push_str(text);
        } else {
            segs.push(TemplateSegment::Literal(text.to_string()));
        }
    };

    let mut cursor = 0usize;
    while cursor < template.len() {
        let tail = &template[cursor..];
        let Some(rel_open) = tail.find("{{") else {
            push_literal(&mut segments, tail);
            break;
        };

        if rel_open > 0 {
            push_literal(&mut segments, &tail[..rel_open]);
        }

        let brace_run_start = cursor + rel_open;
        let brace_run_len = template[brace_run_start..]
            .bytes()
            .take_while(|b| *b == b'{')
            .count();

        // When 3+ consecutive `{` occur (e.g. `{{{var}}}`), emit excess leading `{` as literals
        // so the innermost `{{` pairs cleanly with `}}`.
        let open_pos = if brace_run_len > 2 {
            let extra = brace_run_len - 2;
            push_literal(&mut segments, &template[brace_run_start..brace_run_start + extra]);
            brace_run_start + extra
        } else {
            brace_run_start
        };

        let after_open = &template[open_pos + 2..];
        let next_close = after_open.find("}}");
        let next_open = after_open.find("{{");

        match (next_open, next_close) {
            (Some(nested_rel), Some(close_rel)) if nested_rel < close_rel => {
                // Unclosed `{{` before another `{{`: treat prefix up to nested `{{` as literal.
                let literal_end = open_pos + 2 + nested_rel;
                push_literal(&mut segments, &template[open_pos..literal_end]);
                cursor = literal_end;
            }
            (_, Some(close_rel)) => {
                let raw_inner = &after_open[..close_rel];
                let trimmed = raw_inner.trim();
                let token_end = open_pos + 2 + close_rel + 2;
                let raw_span = &template[open_pos..token_end];
                if is_valid_variable_name(trimmed) {
                    segments.push(TemplateSegment::Variable {
                        raw: raw_span.to_string(),
                        name: trimmed.to_string(),
                    });
                } else {
                    push_literal(&mut segments, raw_span);
                }
                cursor = token_end;
            }
            (_, None) => {
                push_literal(&mut segments, &template[open_pos..]);
                break;
            }
        }
    }

    segments
}

/// Extract unique `{{variable_name}}` identifiers from `template` in first-appearance order.
pub fn extract_template_variables(template: &str) -> Vec<String> {
    let mut vars: Vec<String> = Vec::new();
    for seg in parse_template_segments(template) {
        if let TemplateSegment::Variable { name, .. } = seg {
            if !vars.iter().any(|existing| existing == &name) {
                vars.push(name);
            }
        }
    }
    vars
}

/// Compile `template` by substituting every `{{variable_name}}` found in `vars`.
/// Any variable absent from `vars` preserves its original `{{...}}` placeholder text.
pub fn render_prompt_template(template: &str, vars: &[(String, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    for seg in parse_template_segments(template) {
        match seg {
            TemplateSegment::Literal(lit) => out.push_str(&lit),
            TemplateSegment::Variable { raw, name } => {
                if let Some((_, val)) = vars.iter().find(|(k, _)| k.trim() == name) {
                    out.push_str(val);
                } else {
                    out.push_str(&raw);
                }
            }
        }
    }
    out
}

/// Fast BPE token count approximation (~4 UTF-8 scalar chars per token) for live UI telemetry.
pub fn estimate_prompt_tokens(text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let chars = trimmed.chars().count();
    chars.div_ceil(4)
}
