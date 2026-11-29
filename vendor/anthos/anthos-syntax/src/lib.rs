//! # anthos-syntax
//!
//! Zero-C-dependency, infallible, lossless multi-language syntax highlighter, structural
//! [`OutlineSymbol`] AST extractor, and incremental `Anchor`-interpolated [`SyntaxMap`] for
//! Rust, TOML, JSON, Markdown, TypeScript/JS, Python, and Shell.

pub mod cst;
mod css_sql_lexers;
pub mod ident_scan;
pub mod outline;
mod py_md_lexers;
mod rust_lexer;
pub mod syntax_map;
mod sys_web_lexers;
#[cfg(test)]
mod tests;
mod toml_shell;
mod web_data_lexers;

use std::ops::Range;
use std::path::Path;

use anthos_core::SyntaxTheme;
use gpui::{FontStyle, HighlightStyle, SharedString, StyledText};

pub use cst::{
    cst_error_ranges, enclosing_nodes_at_offset, expand_selection_range, extract_injections,
    find_structural_matches, replace_structural_matches, select_text_object, shrink_selection_range,
    tokenize_with_injections, CstKind, EditDelta, GreenElement, GreenNode, GreenToken,
    LanguageInjection, StructuralMatch, SyntaxNodeSpan, SyntaxTree, TextObjectKind,
};
pub use ident_scan::{
    find_identifier_occurrences, identifier_at_position, is_valid_identifier,
    replace_identifier_occurrences,
};
pub use outline::{
    extract_symbol_outline, format_symbol_outline, OutlineSymbol, OutlineSymbolKind,
};
pub use syntax_map::SyntaxMap;

/// Supported workspace and documentation languages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SyntaxLang {
    #[default]
    Rust,
    Toml,
    Json,
    Markdown,
    TypeScript,
    Python,
    Shell,
    Go,
    Cpp,
    Html,
    Css,
    Sql,
    PlainText,
}

impl SyntaxLang {
    /// Infers [`SyntaxLang`] from a file path extension or well-known filename.
    pub fn from_path(path: &Path) -> Self {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(name, "Dockerfile" | "Makefile" | "Justfile" | ".gitignore" | ".env") {
            return Self::Shell;
        }
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "rs" => Self::Rust,
            "toml" | "lock" | "ini" | "yaml" | "yml" => Self::Toml,
            "json" | "jsonc" | "jsonl" => Self::Json,
            "md" | "mdx" | "markdown" => Self::Markdown,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Self::TypeScript,
            "py" | "pyi" => Self::Python,
            "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => Self::Shell,
            "go" => Self::Go,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hxx" | "ino" => Self::Cpp,
            "html" | "htm" | "svg" | "xml" => Self::Html,
            "css" | "scss" | "less" => Self::Css,
            "sql" => Self::Sql,
            _ => Self::PlainText,
        }
    }

    /// Maps a Markdown code-fence info string (`rust`, `go`, `cpp`, `html`, `css`, `sql`, etc.) to [`SyntaxLang`].
    pub fn from_fence_tag(tag: &str) -> Option<Self> {
        let clean = tag
            .trim()
            .split([':', ' ', ','])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match clean.as_str() {
            "rust" | "rs" | "diff" => Some(Self::Rust),
            "toml" | "ini" | "yaml" | "yml" => Some(Self::Toml),
            "json" | "jsonc" | "jsonl" => Some(Self::Json),
            "md" | "markdown" | "mdx" => Some(Self::Markdown),
            "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" => Some(Self::TypeScript),
            "py" | "python" => Some(Self::Python),
            "sh" | "bash" | "zsh" | "shell" | "pwsh" | "powershell" | "console" => {
                Some(Self::Shell)
            }
            "go" | "golang" => Some(Self::Go),
            "c" | "h" | "cc" | "cpp" | "cxx" | "c++" | "hpp" => Some(Self::Cpp),
            "html" | "htm" | "svg" | "xml" => Some(Self::Html),
            "css" | "scss" | "less" => Some(Self::Css),
            "sql" | "postgres" | "sqlite" => Some(Self::Sql),
            "txt" | "text" | "plaintext" => Some(Self::PlainText),
            _ => None,
        }
    }

    /// Automatically infer snippet language from raw source contents.
    pub fn detect(source: &str) -> Self {
        let trimmed = source.trim_start();
        if (trimmed.starts_with('{') && trimmed.contains("\":"))
            || (trimmed.starts_with('[') && trimmed.contains("\":"))
        {
            return Self::Json;
        }
        let low = trimmed.to_ascii_lowercase();
        if trimmed.starts_with("<!DOCTYPE") || trimmed.starts_with("<html") || trimmed.starts_with("<div") {
            return Self::Html;
        }
        if low.starts_with("package ") && trimmed.contains("func ") {
            return Self::Go;
        }
        if trimmed.starts_with("#include ") {
            return Self::Cpp;
        }
        if low.starts_with("select ") || low.starts_with("create table ") {
            return Self::Sql;
        }
        let first_non_comment = trimmed
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
            .unwrap_or("");

        if (first_non_comment.starts_with('[')
            && first_non_comment.ends_with(']')
            && !first_non_comment.starts_with("#["))
            || trimmed.starts_with("[workspace]")
            || trimmed.starts_with("[dependencies]")
            || trimmed.starts_with("[package]")
        {
            return Self::Toml;
        }
        if first_non_comment.starts_with("$ ")
            || first_non_comment.starts_with("cargo ")
            || first_non_comment.starts_with("git ")
            || first_non_comment.starts_with("rustup ")
        {
            return Self::Shell;
        }
        if first_non_comment.starts_with("def ")
            || first_non_comment.starts_with("async def ")
            || first_non_comment.starts_with("from ")
        {
            return Self::Python;
        }
        if first_non_comment.starts_with("export ")
            || first_non_comment.starts_with("interface ")
            || first_non_comment.starts_with("function ")
        {
            return Self::TypeScript;
        }
        if trimmed.starts_with("# ") || trimmed.starts_with("## ") {
            return Self::Markdown;
        }
        Self::Rust
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Toml => "toml",
            Self::Json => "json",
            Self::Markdown => "markdown",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Shell => "sh",
            Self::Go => "go",
            Self::Cpp => "cpp",
            Self::Html => "html",
            Self::Css => "css",
            Self::Sql => "sql",
            Self::PlainText => "plaintext",
        }
    }
}

/// Semantic token categories produced by [`tokenize`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Keyword,
    Type,
    Function,
    Macro,
    String,
    Number,
    Comment,
    DocComment,
    Attribute,
    Lifetime,
    Operator,
    Property,
}

impl TokenKind {
    pub fn to_style(self, palette: &SyntaxTheme) -> HighlightStyle {
        match self {
            Self::Keyword => HighlightStyle {
                color: Some(palette.keyword),
                ..Default::default()
            },
            Self::Type => HighlightStyle {
                color: Some(palette.type_name),
                ..Default::default()
            },
            Self::Function => HighlightStyle {
                color: Some(palette.function),
                ..Default::default()
            },
            Self::Macro => HighlightStyle {
                color: Some(palette.macro_call),
                ..Default::default()
            },
            Self::String => HighlightStyle {
                color: Some(palette.string),
                ..Default::default()
            },
            Self::Number => HighlightStyle {
                color: Some(palette.number),
                ..Default::default()
            },
            Self::Comment => HighlightStyle {
                color: Some(palette.comment),
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
            Self::DocComment => HighlightStyle {
                color: Some(palette.doc_comment),
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
            Self::Attribute => HighlightStyle {
                color: Some(palette.attribute),
                ..Default::default()
            },
            Self::Lifetime => HighlightStyle {
                color: Some(palette.lifetime),
                ..Default::default()
            },
            Self::Operator => HighlightStyle {
                color: Some(palette.operator),
                ..Default::default()
            },
            Self::Property => HighlightStyle {
                color: Some(palette.property),
                ..Default::default()
            },
        }
    }
}

/// Tokenize `source` into sorted, non-overlapping `(byte_range, TokenKind)` spans.
pub fn tokenize(source: &str, lang: SyntaxLang) -> Vec<(Range<usize>, TokenKind)> {
    match lang {
        SyntaxLang::Rust => rust_lexer::tokenize_rust(source),
        SyntaxLang::Toml => toml_shell::tokenize_toml(source),
        SyntaxLang::Json => web_data_lexers::tokenize_json(source),
        SyntaxLang::Markdown => py_md_lexers::tokenize_markdown(source),
        SyntaxLang::TypeScript => web_data_lexers::tokenize_typescript(source),
        SyntaxLang::Python => py_md_lexers::tokenize_python(source),
        SyntaxLang::Shell => toml_shell::tokenize_shell(source),
        SyntaxLang::Go => sys_web_lexers::tokenize_go(source),
        SyntaxLang::Cpp => sys_web_lexers::tokenize_cpp(source),
        SyntaxLang::Html => sys_web_lexers::tokenize_html(source),
        SyntaxLang::Css => css_sql_lexers::tokenize_css(source),
        SyntaxLang::Sql => css_sql_lexers::tokenize_sql(source),
        SyntaxLang::PlainText => Vec::new(),
    }
}

/// Compute GPUI [`HighlightStyle`] byte ranges for `source` (including multi-language injections
/// such as fenced Rust/TS/Python/JSON blocks inside Markdown or JSON raw strings).
pub fn highlight_ranges(
    source: &str,
    lang: SyntaxLang,
    palette: &SyntaxTheme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    cst::tokenize_with_injections(source, lang)
        .into_iter()
        .map(|(range, kind)| (range, kind.to_style(palette)))
        .collect()
}

/// Build a highlighted [`StyledText`] element for a single line or multi-line snippet.
pub fn styled_code(
    source: impl Into<SharedString>,
    lang: SyntaxLang,
    palette: &SyntaxTheme,
) -> StyledText {
    let shared: SharedString = source.into();
    if shared.is_empty() {
        return StyledText::new(shared);
    }
    let highlights = highlight_ranges(shared.as_ref(), lang, palette);
    if highlights.is_empty() {
        StyledText::new(shared)
    } else {
        StyledText::new(shared).with_highlights(highlights)
    }
}
