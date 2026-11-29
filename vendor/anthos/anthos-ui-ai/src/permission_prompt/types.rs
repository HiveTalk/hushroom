use anthos_core::Theme;
use anthos_icons::Lucide;
use anthos_ui::BadgeVariant;
use gpui::Hsla;

/// Security severity tier for a pending tool invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PermissionRisk {
    /// Read-only inspection within workspace boundaries.
    #[default]
    Low,
    /// Scoped workspace mutation or local process invocation.
    Medium,
    /// Unsandboxed shell command, external network egress, or destructive file edit.
    High,
    /// Irreversible DDL, credential access, or production system mutation.
    Critical,
}

impl PermissionRisk {
    pub const ALL: [PermissionRisk; 4] = [
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Critical,
    ];

    /// Numeric severity rank (`0..=3`) aligned with [`Ord`].
    pub const fn severity(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Medium => 1,
            Self::High => 2,
            Self::Critical => 3,
        }
    }

    /// Human-readable badge label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low Risk",
            Self::Medium => "Medium Risk",
            Self::High => "High Risk",
            Self::Critical => "Critical Risk",
        }
    }

    /// Compact single-word severity label.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }

    /// True when policy requires explicit human inspection (`High` or `Critical`).
    pub const fn requires_explicit_review(self) -> bool {
        matches!(self, Self::High | Self::Critical)
    }

    /// Semantic Lucide shield/alert icon for this risk tier.
    pub const fn icon(self) -> Lucide {
        match self {
            Self::Low => Lucide::Shield,
            Self::Medium => Lucide::Info,
            Self::High => Lucide::AlertTriangle,
            Self::Critical => Lucide::OctagonAlert,
        }
    }

    /// Matching `anthos-ui` [`BadgeVariant`] for status pills.
    pub const fn badge_variant(self) -> BadgeVariant {
        match self {
            Self::Low => BadgeVariant::Success,
            Self::Medium => BadgeVariant::Active,
            Self::High => BadgeVariant::Warning,
            Self::Critical => BadgeVariant::Destructive,
        }
    }

    pub(super) fn accent_tokens(self, theme: &Theme) -> (Hsla, Hsla, Hsla) {
        match self {
            Self::Low => (
                theme.status_success_surface(),
                theme.status_success(),
                theme.border,
            ),
            Self::Medium => (
                theme.status_active_surface(),
                theme.status_active(),
                theme.border,
            ),
            Self::High => (
                theme.status_warning_surface(),
                theme.status_warning(),
                theme.status_warning().opacity(0.38),
            ),
            Self::Critical => (
                theme.destructive.opacity(if theme.is_dark { 0.18 } else { 0.12 }),
                theme.destructive,
                theme.destructive.opacity(0.45),
            ),
        }
    }
}

/// Human-in-the-loop resolution for a [`PermissionPrompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PermissionDecision {
    /// Permit only this single invocation.
    AllowOnce,
    /// Permit matching invocations for the remainder of the active session.
    AllowSession,
    /// Block execution and return a policy denial to the calling agent.
    Deny,
}

impl PermissionDecision {
    pub const ALL: [PermissionDecision; 3] = [
        Self::AllowOnce,
        Self::AllowSession,
        Self::Deny,
    ];

    /// True when the tool execution was authorized (`AllowOnce` or `AllowSession`).
    pub const fn is_approved(self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowSession)
    }

    /// Resolved banner status text.
    pub const fn banner_label(self) -> &'static str {
        match self {
            Self::AllowOnce => "Approved once",
            Self::AllowSession => "Approved for session",
            Self::Deny => "Denied",
        }
    }

    /// Action button label.
    pub const fn action_label(self) -> &'static str {
        match self {
            Self::AllowOnce => "Allow Once",
            Self::AllowSession => "Allow for Session",
            Self::Deny => "Deny",
        }
    }

    /// Single-key mnemonic hint rendered inside [`Kbd::xs`].
    pub const fn shortcut_hint(self) -> &'static str {
        match self {
            Self::AllowOnce => "Y",
            Self::AllowSession => "A",
            Self::Deny => "N",
        }
    }

    /// Semantic icon representing the decision.
    pub const fn icon(self) -> Lucide {
        match self {
            Self::AllowOnce => Lucide::Check,
            Self::AllowSession => Lucide::CheckCircle2,
            Self::Deny => Lucide::Ban,
        }
    }

    /// Formats a structured single-line security audit record.
    pub fn format_audit_summary(
        self,
        agent_name: &str,
        tool_name: &str,
        risk: PermissionRisk,
    ) -> String {
        format!(
            "[{}] {} -> {} — {}",
            risk.label(),
            agent_name,
            tool_name,
            self.banner_label()
        )
    }
}
