use anthos_icons::Lucide;

/// Epistemic grounding level of an AI-assisted claim or computed Stage block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConfidenceTier {
    /// Grounded in deterministic code execution, AST/file check, or mathematical invariant.
    Verified,
    /// Strong multi-source corroboration (intentionally distinct from `Verified` proof).
    #[default]
    High,
    /// Plausible inference requiring human verification before consequential action.
    NeedsReview,
    /// Uncorroborated or speculative claim lacking direct source evidence.
    Unsupported,
}

impl ConfidenceTier {
    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "verified" | "proven" | "exact" => Self::Verified,
            "needs_review" | "needsreview" | "medium" | "uncertain" | "caution" => {
                Self::NeedsReview
            }
            "unsupported" | "low" | "unverified" | "speculative" => Self::Unsupported,
            _ => Self::High,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::High => "high",
            Self::NeedsReview => "needs_review",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::High => "High Conf",
            Self::NeedsReview => "Needs Review",
            Self::Unsupported => "Unsupported",
        }
    }

    pub fn icon(self) -> Lucide {
        match self {
            Self::Verified => Lucide::CheckCircle2,
            Self::High => Lucide::Sparkles,
            Self::NeedsReview => Lucide::AlertCircle,
            Self::Unsupported => Lucide::AlertTriangle,
        }
    }
}

/// Operational, architectural, or workflow risk level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RiskSeverity {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

impl RiskSeverity {
    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "critical" | "blocker" | "severe" => Self::Critical,
            "high" | "danger" => Self::High,
            "medium" | "moderate" | "warn" | "warning" => Self::Medium,
            _ => Self::Low,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low Risk",
            Self::Medium => "Med Risk",
            Self::High => "High Risk",
            Self::Critical => "Critical Risk",
        }
    }

    pub fn icon(self) -> Lucide {
        match self {
            Self::Low => Lucide::Shield,
            Self::Medium => Lucide::Info,
            Self::High => Lucide::AlertTriangle,
            Self::Critical => Lucide::Ban,
        }
    }
}

/// Human-in-the-loop review and ownership lifecycle state for AI-generated artifacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReviewState {
    Draft,
    #[default]
    AiExtracted,
    InReview,
    Approved,
    Escalated,
}

impl ReviewState {
    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "draft" => Self::Draft,
            "in_review" | "inreview" | "pending" => Self::InReview,
            "approved" | "accepted" | "signed_off" => Self::Approved,
            "escalated" | "rejected" | "flagged" => Self::Escalated,
            _ => Self::AiExtracted,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::AiExtracted => "ai_extracted",
            Self::InReview => "in_review",
            Self::Approved => "approved",
            Self::Escalated => "escalated",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::AiExtracted => "AI Synthesized",
            Self::InReview => "In Review",
            Self::Approved => "Approved",
            Self::Escalated => "Escalated",
        }
    }

    pub fn icon(self) -> Lucide {
        match self {
            Self::Draft => Lucide::File,
            Self::AiExtracted => Lucide::Bot,
            Self::InReview => Lucide::Eye,
            Self::Approved => Lucide::Check,
            Self::Escalated => Lucide::AlertTriangle,
        }
    }

    /// Cycles human review state on click (`AiExtracted -> InReview -> Approved -> Escalated -> InReview`).
    pub fn next_human_state(self) -> Self {
        match self {
            Self::Draft | Self::AiExtracted => Self::InReview,
            Self::InReview => Self::Approved,
            Self::Approved => Self::Escalated,
            Self::Escalated => Self::InReview,
        }
    }
}
