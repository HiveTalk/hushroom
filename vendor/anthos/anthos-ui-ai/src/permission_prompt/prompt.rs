use std::sync::Arc;

use anthos_icons::Lucide;
use anthos_syntax::SyntaxLang;
use gpui::{App, ElementId, IntoElement, SharedString, Window};

use super::types::{PermissionDecision, PermissionRisk};

/// Security approval gate card for human-in-the-loop agent tool calls.
#[derive(IntoElement)]
pub struct PermissionPrompt {
    pub(super) id: ElementId,
    pub(super) agent_name: SharedString,
    pub(super) tool_name: SharedString,
    pub(super) risk: PermissionRisk,
    pub(super) target_scope: Option<SharedString>,
    pub(super) scope_icon: Option<Lucide>,
    pub(super) command_preview: Option<SharedString>,
    pub(super) preview_filename: Option<SharedString>,
    pub(super) preview_lang: Option<SyntaxLang>,
    pub(super) preview_diff: bool,
    pub(super) rationale: Option<SharedString>,
    pub(super) controlled_decision: Option<Option<PermissionDecision>>,
    pub(super) default_decision: Option<PermissionDecision>,
    pub(super) disabled: bool,
    pub(super) on_decide: Option<Arc<dyn Fn(PermissionDecision, &mut Window, &mut App) + 'static>>,
}

impl PermissionPrompt {
    pub fn new(id: impl Into<ElementId>, tool_name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            agent_name: "Autonomous Agent".into(),
            tool_name: tool_name.into(),
            risk: PermissionRisk::Medium,
            target_scope: None,
            scope_icon: None,
            command_preview: None,
            preview_filename: None,
            preview_lang: None,
            preview_diff: false,
            rationale: None,
            controlled_decision: None,
            default_decision: None,
            disabled: false,
            on_decide: None,
        }
    }

    /// Calling agent or subagent identity (`"Workspace Executor"`, `"Claude 4.5 Opus"`).
    pub fn agent_name(mut self, agent_name: impl Into<SharedString>) -> Self {
        self.agent_name = agent_name.into();
        self
    }

    /// Security risk classification for this invocation.
    pub fn risk(mut self, risk: PermissionRisk) -> Self {
        self.risk = risk;
        self
    }

    /// Target resource scope (workspace path, database URI, or network host).
    pub fn target_scope(mut self, scope: impl Into<SharedString>) -> Self {
        self.target_scope = Some(scope.into());
        self
    }

    /// Explicit Lucide icon for the target scope chip (inferred from prefix when omitted).
    pub fn scope_icon(mut self, icon: Lucide) -> Self {
        self.scope_icon = Some(icon);
        self
    }

    /// Monospace command payload, SQL statement, or unified diff preview.
    pub fn command_preview(mut self, preview: impl Into<SharedString>) -> Self {
        self.command_preview = Some(preview.into());
        self
    }

    /// Optional header title for the embedded preview block (`"bash"`, `"migration.sql"`).
    pub fn preview_filename(mut self, filename: impl Into<SharedString>) -> Self {
        self.preview_filename = Some(filename.into());
        self
    }

    /// Explicit syntax highlighter language for the preview payload.
    pub fn preview_lang(mut self, lang: SyntaxLang) -> Self {
        self.preview_lang = Some(lang);
        self
    }

    /// Parse leading `+ ` / `- ` lines in `command_preview` as a unified diff.
    pub fn preview_diff(mut self, enabled: bool) -> Self {
        self.preview_diff = enabled;
        self
    }

    /// Agent-provided explanation for why this tool call is required.
    pub fn rationale(mut self, rationale: impl Into<SharedString>) -> Self {
        self.rationale = Some(rationale.into());
        self
    }

    /// Controlled resolved decision (renders the resolved state banner immediately).
    pub fn decision(mut self, decision: PermissionDecision) -> Self {
        self.controlled_decision = Some(Some(decision));
        self
    }

    /// Controlled optional decision (`None` = pending approval, `Some(d)` = resolved).
    pub fn controlled_decision(mut self, decision: Option<PermissionDecision>) -> Self {
        self.controlled_decision = Some(decision);
        self
    }

    /// Initial decision when uncontrolled.
    pub fn default_decision(mut self, decision: PermissionDecision) -> Self {
        self.default_decision = Some(decision);
        self
    }

    /// Disable interactive decision buttons while keeping preview inspectable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Callback invoked when the user approves (`AllowOnce` / `AllowSession`) or denies (`Deny`).
    pub fn on_decide(
        mut self,
        handler: impl Fn(PermissionDecision, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_decide = Some(Arc::new(handler));
        self
    }

    /// Formats a concise audit summary for logging or telemetry feeds.
    pub fn format_summary(
        agent_name: &str,
        tool_name: &str,
        risk: PermissionRisk,
        scope: Option<&str>,
    ) -> String {
        match scope {
            Some(s) if !s.is_empty() => {
                format!(
                    "[{}] {} requested {} on {}",
                    risk.short_label(),
                    agent_name,
                    tool_name,
                    s
                )
            }
            _ => format!("[{}] {} requested {}", risk.short_label(), agent_name, tool_name),
        }
    }
}
