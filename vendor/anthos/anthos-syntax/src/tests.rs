//! Unit tests for multi-language scanners, `OutlineSymbol` extraction, and `SyntaxMap`
//! `Anchor` interpolation + incremental reparsing.

use std::ops::Range;
use std::path::Path;

use anthos_buffer::CodeBuffer;

use crate::{
    cst, extract_symbol_outline, format_symbol_outline, tokenize, OutlineSymbolKind, SyntaxLang,
    SyntaxMap, SyntaxTree, TokenKind,
};

fn assert_valid_spans(src: &str, spans: &[(Range<usize>, TokenKind)]) {
    let mut prev_end = 0usize;
    for (range, _) in spans {
        assert!(range.start < range.end, "empty or inverted span: {range:?}");
        assert!(
            range.start >= prev_end,
            "overlapping span: {range:?} < {prev_end}"
        );
        assert!(range.end <= src.len(), "out of bounds span: {range:?}");
        assert!(src.is_char_boundary(range.start), "start not UTF-8 boundary");
        assert!(src.is_char_boundary(range.end), "end not UTF-8 boundary");
        prev_end = range.end;
    }
}

#[test]
fn highlights_rust_lifetimes_raw_strings_macros_and_methods() {
    let src = r##"/// Doc comment with ἄνθος unicode
#[derive(Clone, Debug)]
pub fn greet<'static>(name: &'a str) -> SharedString {
    /* outer /* nested */ comment */
    let ch = 'x';
    let raw = r#"hello "world"!"#;
    Button::new("id", format!("Hi {name}")).variant(ButtonVariant::Outline)
}"##;
    let spans = tokenize(src, SyntaxLang::Rust);
    assert_valid_spans(src, &spans);

    let kinds: Vec<(&str, TokenKind)> = spans.iter().map(|(r, k)| (&src[r.clone()], *k)).collect();
    assert!(kinds.contains(&("/// Doc comment with ἄνθος unicode", TokenKind::DocComment)));
    assert!(kinds.contains(&("#[derive(Clone, Debug)]", TokenKind::Attribute)));
    assert!(kinds.contains(&("pub", TokenKind::Keyword)));
    assert!(kinds.contains(&("fn", TokenKind::Keyword)));
    assert!(kinds.contains(&("greet", TokenKind::Function)));
    assert!(kinds.contains(&("'static", TokenKind::Lifetime)));
    assert!(kinds.contains(&("/* outer /* nested */ comment */", TokenKind::Comment)));
    assert!(kinds.contains(&(r##"r#"hello "world"!"#"##, TokenKind::String)));
    assert!(kinds.contains(&("format!", TokenKind::Macro)));
}

#[test]
fn tokenizes_all_seven_languages_without_overlap() {
    let toml = "[dependencies]\nanthos = { version = \"0.1\", features = [\"icons\"] }\n";
    assert_eq!(SyntaxLang::detect(toml), SyntaxLang::Toml);
    assert_valid_spans(toml, &tokenize(toml, SyntaxLang::Toml));

    let json = "{\n  // comment\n  \"model\": \"qwen3\",\n  \"max_tokens\": 4096,\n  \"stream\": true\n}";
    assert_eq!(SyntaxLang::from_path(Path::new("config.json")), SyntaxLang::Json);
    let json_spans = tokenize(json, SyntaxLang::Json);
    assert_valid_spans(json, &json_spans);
    let json_kinds: Vec<(&str, TokenKind)> =
        json_spans.iter().map(|(r, k)| (&json[r.clone()], *k)).collect();
    assert!(json_kinds.contains(&("\"model\"", TokenKind::Property)));
    assert!(json_kinds.contains(&("\"qwen3\"", TokenKind::String)));
    assert!(json_kinds.contains(&("4096", TokenKind::Number)));
    assert!(json_kinds.contains(&("true", TokenKind::Keyword)));

    let ts = "/** JSDoc */\n@Component\nexport class AgentRunner {\n  async execute(cmd: string): Promise<number> {\n    return `ok: ${cmd}`.length;\n  }\n}\n";
    assert_eq!(SyntaxLang::from_path(Path::new("runner.ts")), SyntaxLang::TypeScript);
    assert_valid_spans(ts, &tokenize(ts, SyntaxLang::TypeScript));

    let py = "class Worker:\n    \"\"\"Docstring\"\"\"\n    @staticmethod\n    async def run(limit: int = 10) -> str:\n        return f'done {limit}'\n";
    assert_eq!(SyntaxLang::from_path(Path::new("worker.py")), SyntaxLang::Python);
    assert_valid_spans(py, &tokenize(py, SyntaxLang::Python));

    let md = "# Heading\n\n> Callout quote\n\n- Use `SyntaxMap` in **Studio** via [docs](https://anthos.local)\n\n```rust\nfn main() {}\n```\n";
    assert_eq!(SyntaxLang::from_path(Path::new("README.md")), SyntaxLang::Markdown);
    assert_valid_spans(md, &tokenize(md, SyntaxLang::Markdown));

    let sh = "cargo run --release -p anthos-harness";
    assert_eq!(SyntaxLang::detect(sh), SyntaxLang::Shell);
    assert_valid_spans(sh, &tokenize(sh, SyntaxLang::Shell));
}

#[test]
fn extracts_nested_symbol_outlines_across_rust_ts_python_and_markdown() {
    let rust_src = "\
pub struct Engine {
    pub workers: usize,
}

impl Engine {
    pub fn new(workers: usize) -> Self {
        Self { workers }
    }

    pub async fn run(&self) -> Result<(), String> {
        Ok(())
    }
}
";
    let syms = extract_symbol_outline(rust_src, SyntaxLang::Rust);
    assert_eq!(syms.len(), 4);
    assert_eq!(syms[0].name, "Engine");
    assert_eq!(syms[0].kind, OutlineSymbolKind::Struct);
    assert_eq!((syms[0].start_line, syms[0].end_line), (1, 3));
    assert_eq!(syms[1].kind, OutlineSymbolKind::Impl);
    assert_eq!((syms[1].start_line, syms[1].end_line), (5, 13));
    assert_eq!(syms[2].name, "new");
    assert_eq!(syms[2].kind, OutlineSymbolKind::Method);
    assert_eq!(syms[2].depth, 1);
    assert_eq!((syms[2].start_line, syms[2].end_line), (6, 8));
    assert_eq!(syms[3].name, "run");
    assert_eq!((syms[3].start_line, syms[3].end_line), (10, 12));

    let formatted = format_symbol_outline("src/engine.rs", 13, &syms);
    assert!(formatted.contains("[st] Engine (L1-L3)"));
    assert!(formatted.contains("[mt] new (L6-L8)"));

    let py_src = "class Pool:\n    def acquire(self):\n        return 1\n\ndef standalone():\n    return 2\n";
    let py_syms = extract_symbol_outline(py_src, SyntaxLang::Python);
    assert_eq!(py_syms.len(), 3);
    assert_eq!(py_syms[0].kind, OutlineSymbolKind::Class);
    assert_eq!(py_syms[1].kind, OutlineSymbolKind::Method);
    assert_eq!(py_syms[1].parent.as_deref(), Some("Pool"));
    assert_eq!(py_syms[2].kind, OutlineSymbolKind::Function);
    assert_eq!(py_syms[2].depth, 0);
}

#[test]
fn syntax_map_interpolates_anchors_before_reparse_and_splices_incrementally() {
    let mut lines = Vec::new();
    for i in 0..30 {
        lines.push(format!("pub fn step_{i}() -> usize {{ {i} }}"));
    }
    let initial = lines.join("\n");
    let mut buf = CodeBuffer::new(initial);
    let mut smap = SyntaxMap::new(&buf.snapshot(), SyntaxLang::Rust);
    assert_eq!(smap.full_reparse_count(), 1);
    assert_eq!(smap.symbols().len(), 30);

    // Insert a prefix comment on line 1 without reparsing yet: Anchor interpolation must
    // immediately shift downstream function tokens by the exact inserted byte count!
    let inserted = "// header note\n";
    buf.edit_transactional([(0..0, inserted)]);
    let snap_after_insert = buf.snapshot();
    let shifted = smap.interpolate_tokens_in_range(&snap_after_insert, 0..snap_after_insert.len());
    let first_pub = shifted
        .iter()
        .find(|(_, k)| *k == TokenKind::Keyword)
        .expect("interpolated pub keyword");
    assert_eq!(&snap_after_insert.text()[first_pub.0.clone()], "pub");
    assert_eq!(first_pub.0.start, inserted.len());

    // Now run incremental reparse on a localized mid-file edit:
    assert!(smap.reparse(&snap_after_insert));
    let mid_target = "pub fn step_15() -> usize { 15 }";
    let mid_replacement = "pub fn step_15_updated() -> usize { 1500 }";
    buf.replace_unique_exact(mid_target, mid_replacement)
        .expect("replace mid function");
    let snap_mid = buf.snapshot();
    assert!(smap.reparse(&snap_mid));
    assert!(
        smap.incremental_reparse_count() >= 1,
        "localized mid-file edit should use incremental window splice"
    );
    assert!(smap.symbols().iter().any(|s| s.name == "step_15_updated"));
}

#[test]
fn polyglot_go_cpp_html_css_sql_and_plaintext_roundtrip_and_injections() {
    let cases = [
        (SyntaxLang::Go, "package main\n\ntype Server struct{}\nfunc (s *Server) Serve() {}\n"),
        (SyntaxLang::Cpp, "#include <vector>\nnamespace app {\nclass Engine {\npublic:\n    int step() { return 1; }\n};\n}\n"),
        (SyntaxLang::Html, "<!DOCTYPE html>\n<html><body>\n<h1>Hello</h1>\n<script>export function boot() { return 1; }</script>\n<style>body { color: #ff00aa; margin: 12px; }</style>\n</body></html>\n"),
        (SyntaxLang::Css, "@media screen {\n  .card { padding: 8px; --accent: #123456; }\n}\n"),
        (SyntaxLang::Sql, "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\nSELECT name FROM users WHERE id = 1;\n"),
        (SyntaxLang::PlainText, "Plain notes without syntax errors { ( [\n"),
    ];
    for (lang, src) in cases {
        let tree = SyntaxTree::parse(src, lang);
        assert_eq!(tree.reconstruct_source(), src, "lossless mismatch for {lang:?}");
        assert!(!tree.has_errors(), "unexpected CST error for {lang:?}");
    }
    assert_eq!(SyntaxLang::from_path(Path::new("notes.txt")), SyntaxLang::PlainText);
    assert_eq!(SyntaxLang::from_path(Path::new("main.go")), SyntaxLang::Go);
    assert_eq!(SyntaxLang::from_path(Path::new("core.hpp")), SyntaxLang::Cpp);
    assert_eq!(SyntaxLang::from_path(Path::new("index.html")), SyntaxLang::Html);
    assert_eq!(SyntaxLang::from_path(Path::new("app.css")), SyntaxLang::Css);
    assert_eq!(SyntaxLang::from_path(Path::new("schema.sql")), SyntaxLang::Sql);

    let go_syms = extract_symbol_outline(cases[0].1, SyntaxLang::Go);
    assert!(go_syms.iter().any(|s| s.name == "Serve" && s.parent.as_deref() == Some("Server")));

    let html_injs = cst::extract_injections(cases[2].1, SyntaxLang::Html);
    assert_eq!(html_injs.len(), 2);
    assert_eq!(html_injs[0].lang, SyntaxLang::TypeScript);
    assert_eq!(html_injs[1].lang, SyntaxLang::Css);
}
