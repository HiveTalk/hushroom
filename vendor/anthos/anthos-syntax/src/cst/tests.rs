//! Deterministic offline tests for the pure-Rust lossless CST, `EditDelta` incremental subtree
//! reuse (`Arc::ptr_eq`), broken-syntax error recovery, multi-language injections, and smart selection.

use std::sync::Arc;

use crate::{SyntaxLang, TokenKind};

use super::{
    cst_error_ranges, enclosing_nodes_at_offset, expand_selection_range, extract_injections,
    find_structural_matches, replace_structural_matches, select_text_object, shrink_selection_range,
    tokenize_with_injections, CstKind, EditDelta, SyntaxTree, TextObjectKind,
};

#[test]
fn lossless_cst_round_trips_exact_bytes_across_all_seven_languages() {
    let samples = [
        (
            SyntaxLang::Rust,
            "// ἄνθος header\r\n#[derive(Debug)]\r\npub struct Node {\r\n    pub id: u64,\r\n}\r\n\r\nimpl Node {\r\n    pub fn label(&self) -> &'static str { \"ok\" }\r\n}\r\n",
        ),
        (
            SyntaxLang::TypeScript,
            "export class AgentHost {\n  async run(cmd: string): Promise<boolean> {\n    return cmd.length > 0;\n  }\n}\n",
        ),
        (
            SyntaxLang::Python,
            "class Supervisor:\n    def step(self, x: int) -> int:\n        return x + 1\n\ndef boot():\n    return Supervisor()\n",
        ),
        (
            SyntaxLang::Json,
            "{\n  \"title\": \"Stage\",\n  \"panes\": [{ \"id\": \"p1\", \"blocks\": [] }]\n}\n",
        ),
        (
            SyntaxLang::Toml,
            "[package]\nname = \"anthos\"\nversion = \"0.0.1\"\n",
        ),
        (
            SyntaxLang::Markdown,
            "# Overview\n\nSome **bold** notes.\n\n```rust\npub fn demo() -> usize { 42 }\n```\n",
        ),
        (
            SyntaxLang::Shell,
            "#!/usr/bin/env bash\ndeploy_app() {\n  cargo check --offline\n}\n",
        ),
    ];

    for (lang, src) in samples {
        let tree = SyntaxTree::parse(src, lang);
        assert_eq!(tree.byte_len(), src.len(), "byte_len mismatch for {lang:?}");
        assert_eq!(
            tree.reconstruct_source(),
            src,
            "lossless source reconstruction failed for {lang:?}"
        );
        assert!(!tree.has_errors(), "valid sample had CST errors for {lang:?}");
    }
}

#[test]
fn broken_syntax_recovers_as_error_node_without_dropping_bytes_or_downstream_items() {
    let broken_rust = "\
pub fn first_ok() -> u32 { 1 }

pub fn broken_mid(x: i32 {
    let s = \"unclosed string
    let stray = ) + 1;
}

pub fn after_broken() -> bool {
    true
}
";
    let tree = SyntaxTree::parse(broken_rust, SyntaxLang::Rust);
    assert_eq!(tree.reconstruct_source(), broken_rust);
    assert!(tree.has_errors());
    let err_ranges = cst_error_ranges(&tree);
    assert!(!err_ranges.is_empty(), "expected ErrorNode spans on broken syntax");

    let top_labels: Vec<String> = tree
        .top_level_nodes()
        .into_iter()
        .filter_map(|(_, n)| n.label.as_ref().map(|s| s.to_string()))
        .collect();
    assert!(top_labels.contains(&"first_ok".to_string()));
    assert!(top_labels.contains(&"after_broken".to_string()));
}

#[test]
fn incremental_reparse_reuses_untouched_arc_subtrees_in_o1() {
    let mut items = Vec::new();
    for i in 0..20 {
        items.push(format!("pub fn worker_{i}(v: usize) -> usize {{\n    v + {i}\n}}\n"));
    }
    let src_v1 = items.join("\n");
    let tree_v1 = SyntaxTree::parse(&src_v1, SyntaxLang::Rust);
    let nodes_v1 = tree_v1.top_level_nodes();
    assert_eq!(nodes_v1.len(), 20);

    // Edit strictly inside `worker_10` (`v + 10` -> `v + 10_000`)
    let target = "v + 10";
    let replacement = "v + 10_000";
    let start_byte = src_v1.find(target).expect("target in worker_10");
    let old_end_byte = start_byte + target.len();
    let new_end_byte = start_byte + replacement.len();
    let mut src_v2 = String::with_capacity(src_v1.len() + 4);
    src_v2.push_str(&src_v1[..start_byte]);
    src_v2.push_str(replacement);
    src_v2.push_str(&src_v1[old_end_byte..]);

    let tree_v2 = tree_v1.reparse_incremental(
        &src_v2,
        EditDelta {
            start_byte,
            old_end_byte,
            new_end_byte,
        },
    );
    assert_eq!(tree_v2.reconstruct_source(), src_v2);
    let nodes_v2 = tree_v2.top_level_nodes();
    assert_eq!(nodes_v2.len(), 20);

    // Prefix (`worker_0..worker_8`) and suffix (`worker_12..worker_19`) MUST share the exact `Arc`!
    for idx in 0..8 {
        assert!(
            Arc::ptr_eq(&nodes_v1[idx].1, &nodes_v2[idx].1),
            "prefix item {idx} should reuse exact Arc<GreenNode>"
        );
    }
    for idx in 12..20 {
        assert!(
            Arc::ptr_eq(&nodes_v1[idx].1, &nodes_v2[idx].1),
            "suffix item {idx} should reuse exact Arc<GreenNode>"
        );
    }
    assert!(
        !Arc::ptr_eq(&nodes_v1[10].1, &nodes_v2[10].1),
        "edited worker_10 must be freshly reparsed"
    );
}

#[test]
fn language_injections_highlight_fenced_markdown_and_rust_json_raw_strings() {
    let md = "\
# Guide

```rust
pub fn compute<'a>(x: &'a str) -> usize {
    format!(\"{x}\").len()
}
```

```json
{\"enabled\": true, \"budget\": 4096}
```
";
    let md_injs = extract_injections(md, SyntaxLang::Markdown);
    assert_eq!(md_injs.len(), 2);
    assert_eq!(md_injs[0].lang, SyntaxLang::Rust);
    assert_eq!(md_injs[1].lang, SyntaxLang::Json);

    let spans = tokenize_with_injections(md, SyntaxLang::Markdown);
    let mut prev = 0usize;
    for (r, _) in &spans {
        assert!(r.start < r.end && r.start >= prev && r.end <= md.len());
        prev = r.end;
    }
    let slice_kinds: Vec<(&str, TokenKind)> =
        spans.iter().map(|(r, k)| (&md[r.clone()], *k)).collect();
    assert!(slice_kinds.contains(&("fn", TokenKind::Keyword)));
    assert!(slice_kinds.contains(&("compute", TokenKind::Function)));
    assert!(slice_kinds.contains(&("'a", TokenKind::Lifetime)));
    assert!(slice_kinds.contains(&("format!", TokenKind::Macro)));
    assert!(slice_kinds.contains(&("\"enabled\"", TokenKind::Property)));
    assert!(slice_kinds.contains(&("4096", TokenKind::Number)));

    // Rust raw string containing JSON object
    let rust_with_json = "let spec = r#\"{\"title\": \"Bento\", \"count\": 3}\"#;\n";
    let rs_injs = extract_injections(rust_with_json, SyntaxLang::Rust);
    assert_eq!(rs_injs.len(), 1);
    assert_eq!(rs_injs[0].lang, SyntaxLang::Json);
    let rs_spans = tokenize_with_injections(rust_with_json, SyntaxLang::Rust);
    let rs_kinds: Vec<(&str, TokenKind)> = rs_spans
        .iter()
        .map(|(r, k)| (&rust_with_json[r.clone()], *k))
        .collect();
    assert!(rs_kinds.contains(&("\"title\"", TokenKind::Property)));
    assert!(rs_kinds.contains(&("3", TokenKind::Number)));
}

#[test]
fn enclosing_nodes_and_smart_selection_expand_and_shrink_hierarchically() {
    let src = "\
impl Engine {
    pub fn execute(&self, limit: usize) -> usize {
        if limit > 0 {
            limit + 1
        } else {
            0
        }
    }
}
";
    let tree = SyntaxTree::parse(src, SyntaxLang::Rust);
    let cursor = src.find("limit + 1").unwrap() + 2;
    let chain = enclosing_nodes_at_offset(&tree, cursor);
    let kinds: Vec<CstKind> = chain.iter().map(|s| s.kind).collect();
    assert_eq!(kinds.first(), Some(&CstKind::Block));
    assert!(kinds.contains(&CstKind::MethodItem));
    assert!(kinds.contains(&CstKind::ImplItem));
    assert_eq!(kinds.last(), Some(&CstKind::SourceFile));

    // Progressive expand: cursor -> `limit` token -> inner `{ limit + 1 }` -> outer `{ if ... }` -> `pub fn execute` -> `impl Engine`
    let r1 = expand_selection_range(&tree, cursor..cursor);
    assert_eq!(&src[r1.clone()], "limit");
    let r2 = expand_selection_range(&tree, r1.clone());
    assert!(r2.start < r1.start && r2.end > r1.end);
    let r3 = expand_selection_range(&tree, r2.clone());
    assert!(r3.start <= r2.start && r3.end >= r2.end);

    let shrunk = shrink_selection_range(&tree, 0..src.len(), cursor);
    assert!(shrunk.len() < src.len());
    assert!(shrunk.start <= cursor && shrunk.end >= cursor);
}

#[test]
fn expression_cst_nodes_text_objects_and_structural_metavar_search_replace() {
    let src = "\
#[derive(Debug, Clone)]
pub fn process(items: Vec<i32>) -> i32 {
    let mapper = |x| x + 1;
    let total = helper(items.len(), 42);
    println!(\"sum={}\", total);
    match total {
        0 => 10,
        n => mapper(n),
    }
}
";
    let tree = SyntaxTree::parse(src, SyntaxLang::Rust);
    assert_eq!(tree.reconstruct_source(), src);
    assert!(!tree.has_errors());

    // Verify CallExpr, MacroInvokeExpr, ClosureExpr, LetBinding, MatchExpr, and MatchArm nodes!
    let call_off = src.find("helper(").unwrap() + 2;
    let call_chain: Vec<CstKind> = enclosing_nodes_at_offset(&tree, call_off)
        .iter()
        .map(|s| s.kind)
        .collect();
    assert!(call_chain.contains(&CstKind::CallExpr));
    assert!(call_chain.contains(&CstKind::LetBinding));

    let arm_off = src.find("0 => 10").unwrap() + 2;
    let arm_chain: Vec<CstKind> = enclosing_nodes_at_offset(&tree, arm_off)
        .iter()
        .map(|s| s.kind)
        .collect();
    assert!(arm_chain.contains(&CstKind::MatchArm));
    assert!(arm_chain.contains(&CstKind::MatchExpr));

    // Text-object selection: InsideCall (`items.len(), 42`) and InsideFunction
    let inside_call = select_text_object(&tree, call_off, TextObjectKind::InsideCall).unwrap();
    assert_eq!(&src[inside_call], "items.len(), 42");
    let inside_fn = select_text_object(&tree, call_off, TextObjectKind::InsideFunction).unwrap();
    assert!(src[inside_fn].contains("let total = helper"));

    // Structural `$METAVAR` search & replace across balanced CST subtrees
    let matches = find_structural_matches(&tree, src, "helper($A, $B)");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].captures.get("A").map(String::as_str), Some("items.len()"));
    assert_eq!(matches[0].captures.get("B").map(String::as_str), Some("42"));

    let (rewritten, count) =
        replace_structural_matches(&tree, src, "println!($FMT, $VAL)", "tracing::info!($FMT, $VAL)");
    assert_eq!(count, 1);
    assert!(rewritten.contains("tracing::info!(\"sum={}\", total);"));
}
