use super::*;

#[test]
fn extracts_deduplicated_variables_with_whitespace_and_malformed_braces() {
    let tpl = "Review {{ repo_name }} PR #{{pr_id}} in {{repo_name}} with {{{strict_mode}}} and {{unclosed {{ final_var }} {{}} {{ bad space }} {single}";
    let vars = extract_template_variables(tpl);
    assert_eq!(
        vars,
        vec![
            "repo_name".to_string(),
            "pr_id".to_string(),
            "strict_mode".to_string(),
            "final_var".to_string(),
        ]
    );
}

#[test]
fn renders_prompt_template_preserving_unbound_and_outer_json_braces() {
    let tpl = "Role: {{ user_name }} | Payload: {{{json_slot}}} | Unbound: {{missing_key}}";
    let rendered = render_prompt_template(
        tpl,
        &[
            ("user_name".to_string(), "Ada Lovelace".to_string()),
            ("json_slot".to_string(), "\"ok\": true".to_string()),
        ],
    );
    assert_eq!(
        rendered,
        "Role: Ada Lovelace | Payload: {\"ok\": true} | Unbound: {{missing_key}}"
    );
}

#[test]
fn estimates_prompt_tokens_monotonically() {
    assert_eq!(estimate_prompt_tokens("   "), 0);
    assert_eq!(estimate_prompt_tokens("Rust"), 1);
    assert!(estimate_prompt_tokens("System prompt with several words") > 4);
}
