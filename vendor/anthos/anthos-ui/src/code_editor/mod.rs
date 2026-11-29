//! Editable multi-line GPU syntax-highlighted code workbench (`CodeEditor`).
//!
//! Pairs [`anthos_text::CodeEditorState`] (`Entity<CodeBuffer>` `Rope` + `UndoMap`) with
//! viewport-virtualized line-number & 3-way Git [`GutterDiffKind`] gutters, visible-slice
//! [`anthos_syntax`] lexical runs, live `O(log N)` `Ln / Col` + `LF / CRLF` + multi-caret telemetry,
//! `Ctrl+S` save hooks, and inline agent diff hunk review (`Accept Hunk` / `Reject`).

mod chrome;
mod gutter;
mod highlight;
mod render;

pub use highlight::{
    build_syntax_runs_from_spans, build_syntax_runs_with_palette, make_slice_highlighter,
    make_syntax_highlighter, EditorLineDiagnostic,
};

use std::sync::{Arc, RwLock};

use anthos_core::Disableable;
use anthos_scroll::SmoothScrollState;
use anthos_syntax::{SyntaxLang, SyntaxMap};
use anthos_text::{CodeBuffer, CodeEditorState, GutterDiffKind};
use gpui::{App, ElementId, Entity, IntoElement, SharedString, StyleRefinement, Styled, Window};

#[cfg(target_os = "windows")]
pub(super) const EDITOR_MONO_FONT: &str = "Cascadia Code";
#[cfg(target_os = "macos")]
pub(super) const EDITOR_MONO_FONT: &str = "SF Mono";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(super) const EDITOR_MONO_FONT: &str = "JetBrains Mono";

pub(super) const GUTTER_OVERSCAN_ROWS: u32 = 20;
pub(super) const MIN_EDITOR_ROWS: u32 = 18;

/// Inline agent-proposed patch hunk banner displayed inside [`CodeEditor`].
#[derive(Clone)]
pub struct ProposedCodeHunk {
    pub summary: SharedString,
    pub diff_preview: SharedString,
}

#[derive(IntoElement)]
pub struct CodeEditor {
    pub(super) id: ElementId,
    pub(super) state: Entity<CodeEditorState>,
    pub(super) scroll_state: Option<Entity<SmoothScrollState>>,
    pub(super) lang: SyntaxLang,
    pub(super) syntax_map: Option<Arc<RwLock<SyntaxMap>>>,
    pub(super) diagnostics: Vec<EditorLineDiagnostic>,
    pub(super) diagnostic_revision: u64,
    pub(super) gutter_diff: Vec<(u32, GutterDiffKind)>,
    pub(super) filename: Option<SharedString>,
    pub(super) dirty_override: Option<bool>,
    pub(super) disabled: bool,
    pub(super) proposed_hunk: Option<ProposedCodeHunk>,
    pub(super) style: StyleRefinement,
    pub(super) on_change: Option<Arc<dyn Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static>>,
    pub(super) on_save: Option<Arc<dyn Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static>>,
    pub(super) on_accept_hunk: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_reject_hunk: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    pub(super) on_revert_gutter_row: Option<Arc<dyn Fn(u32, &mut Window, &mut App) + 'static>>,
}

impl CodeEditor {
    pub fn new(id: impl Into<ElementId>, state: Entity<CodeEditorState>) -> Self {
        Self {
            id: id.into(),
            state,
            scroll_state: None,
            lang: SyntaxLang::Rust,
            syntax_map: None,
            diagnostics: Vec::new(),
            diagnostic_revision: 0,
            gutter_diff: Vec::new(),
            filename: None,
            dirty_override: None,
            disabled: false,
            proposed_hunk: None,
            style: StyleRefinement::default(),
            on_change: None,
            on_save: None,
            on_accept_hunk: None,
            on_reject_hunk: None,
            on_revert_gutter_row: None,
        }
    }

    pub fn scroll_state(mut self, scroll: &Entity<SmoothScrollState>) -> Self {
        self.scroll_state = Some(scroll.clone());
        self
    }

    pub fn language(mut self, lang: SyntaxLang) -> Self {
        self.lang = lang;
        self
    }

    pub fn syntax_map(mut self, map: Arc<RwLock<SyntaxMap>>) -> Self {
        self.syntax_map = Some(map);
        self
    }

    pub fn diagnostics(mut self, diagnostics: Vec<EditorLineDiagnostic>, revision: u64) -> Self {
        self.diagnostics = diagnostics;
        self.diagnostic_revision = revision;
        self
    }

    /// Attaches sorted `(buffer_row, GutterDiffKind)` 3-way Git diff stripes alongside line numbers.
    pub fn gutter_diff(mut self, mut entries: Vec<(u32, GutterDiffKind)>) -> Self {
        entries.sort_by_key(|(r, _)| *r);
        self.gutter_diff = entries;
        self
    }

    pub fn filename(mut self, filename: impl Into<SharedString>) -> Self {
        self.filename = Some(filename.into());
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty_override = Some(dirty);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn proposed_hunk(mut self, hunk: Option<ProposedCodeHunk>) -> Self {
        self.proposed_hunk = hunk;
        self
    }

    pub fn on_change(
        mut self,
        f: impl Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(f));
        self
    }

    pub fn on_save(
        mut self,
        f: impl Fn(&Entity<CodeBuffer>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_save = Some(Arc::new(f));
        self
    }

    pub fn on_accept_hunk(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_accept_hunk = Some(Arc::new(f));
        self
    }

    pub fn on_reject_hunk(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_reject_hunk = Some(Arc::new(f));
        self
    }

    pub fn on_revert_gutter_row(mut self, f: impl Fn(u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_revert_gutter_row = Some(Arc::new(f));
        self
    }
}

impl Disableable for CodeEditor {
    fn with_disabled(self, disabled: bool) -> Self {
        CodeEditor::disabled(self, disabled)
    }
}

impl Styled for CodeEditor {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
