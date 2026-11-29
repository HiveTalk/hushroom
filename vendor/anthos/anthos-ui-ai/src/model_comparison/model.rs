use std::sync::Arc;

use anthos_scroll::{ScrollSyncGroup, ScrollSyncMode, SmoothScrollState};
use gpui::{px, App, ElementId, Entity, IntoElement, Pixels, SharedString, Window};

/// Single candidate model completion and latency/cost telemetry for [`ModelComparisonSplit`].
#[derive(Clone, Debug, PartialEq)]
pub struct ModelCandidate {
    pub model_name: SharedString,
    pub provider: SharedString,
    pub response_markdown: SharedString,
    pub ttft_ms: u32,
    pub tokens_per_sec: f32,
    pub total_tokens: u32,
    pub cost_usd: f64,
}

impl ModelCandidate {
    pub fn new(
        model_name: impl Into<SharedString>,
        provider: impl Into<SharedString>,
        response_markdown: impl Into<SharedString>,
    ) -> Self {
        Self {
            model_name: model_name.into(),
            provider: provider.into(),
            response_markdown: response_markdown.into(),
            ttft_ms: 0,
            tokens_per_sec: 0.0,
            total_tokens: 0,
            cost_usd: 0.0,
        }
    }

    pub fn ttft_ms(mut self, ttft_ms: u32) -> Self {
        self.ttft_ms = ttft_ms;
        self
    }

    pub fn tokens_per_sec(mut self, tokens_per_sec: f32) -> Self {
        self.tokens_per_sec = tokens_per_sec;
        self
    }

    pub fn total_tokens(mut self, total_tokens: u32) -> Self {
        self.total_tokens = total_tokens;
        self
    }

    pub fn cost_usd(mut self, cost_usd: f64) -> Self {
        self.cost_usd = cost_usd;
        self
    }
}

/// Human evaluation outcome cast in an A/B [`ModelComparisonSplit`] match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArenaVote {
    LeftBetter,
    RightBetter,
    Tie,
    BothBad,
}

impl ArenaVote {
    pub const ALL: [ArenaVote; 4] = [
        Self::LeftBetter,
        Self::Tie,
        Self::BothBad,
        Self::RightBetter,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::LeftBetter => "A is Better",
            Self::RightBetter => "B is Better",
            Self::Tie => "Tie",
            Self::BothBad => "Both Bad",
        }
    }
}

/// Side-by-side metric comparison winner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArenaSideWinner {
    Left,
    Right,
    Tie,
}

/// Evaluated winner across latency, throughput, and cost telemetry dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaTelemetryComparison {
    /// Lower time-to-first-token (`ttft_ms`) wins.
    pub faster_ttft: ArenaSideWinner,
    /// Higher streaming throughput (`tokens_per_sec`) wins.
    pub higher_throughput: ArenaSideWinner,
    /// Lower generation cost (`cost_usd`) wins.
    pub lower_cost: ArenaSideWinner,
}

/// Compute per-metric winners between `left` (Model A) and `right` (Model B).
pub fn compare_arena_metrics(
    left: &ModelCandidate,
    right: &ModelCandidate,
) -> ArenaTelemetryComparison {
    let faster_ttft = if left.ttft_ms < right.ttft_ms {
        ArenaSideWinner::Left
    } else if right.ttft_ms < left.ttft_ms {
        ArenaSideWinner::Right
    } else {
        ArenaSideWinner::Tie
    };

    let tps_diff = left.tokens_per_sec - right.tokens_per_sec;
    let higher_throughput = if tps_diff.abs() < 0.05 {
        ArenaSideWinner::Tie
    } else if tps_diff > 0.0 {
        ArenaSideWinner::Left
    } else {
        ArenaSideWinner::Right
    };

    let cost_diff = left.cost_usd - right.cost_usd;
    let lower_cost = if cost_diff.abs() < 1e-6 {
        ArenaSideWinner::Tie
    } else if cost_diff < 0.0 {
        ArenaSideWinner::Left
    } else {
        ArenaSideWinner::Right
    };

    ArenaTelemetryComparison {
        faster_ttft,
        higher_throughput,
        lower_cost,
    }
}

/// True when true model names should be visible (`!blind_mode` OR a vote has been cast).
#[inline]
pub fn is_arena_identity_revealed(blind_mode: bool, vote: Option<ArenaVote>) -> bool {
    !blind_mode || vote.is_some()
}

/// Resolve `(display_model_name, display_provider)` respecting blind Arena masking.
pub fn resolve_arena_candidate_label(
    candidate: &ModelCandidate,
    is_left: bool,
    blind_mode: bool,
    vote: Option<ArenaVote>,
) -> (String, String) {
    if is_arena_identity_revealed(blind_mode, vote) {
        (
            candidate.model_name.to_string(),
            candidate.provider.to_string(),
        )
    } else if is_left {
        ("Model A".to_string(), "Blind Arena".to_string())
    } else {
        ("Model B".to_string(), "Blind Arena".to_string())
    }
}

/// Side-by-side A/B LLM Arena response comparison component with synchronized scrolling.
#[derive(IntoElement)]
pub struct ModelComparisonSplit {
    pub(super) id: ElementId,
    pub(super) prompt: Option<SharedString>,
    pub(super) left: ModelCandidate,
    pub(super) right: ModelCandidate,
    pub(super) blind_mode: bool,
    pub(super) controlled_vote: Option<Option<ArenaVote>>,
    pub(super) default_vote: Option<ArenaVote>,
    pub(super) viewport_height: Pixels,
    pub(super) sync_scroll: Option<bool>,
    pub(super) sync_mode: Option<ScrollSyncMode>,
    pub(super) sync_group: Option<Entity<ScrollSyncGroup>>,
    pub(super) left_scroll: Option<Entity<SmoothScrollState>>,
    pub(super) right_scroll: Option<Entity<SmoothScrollState>>,
    pub(super) disabled: bool,
    pub(super) on_vote: Option<Arc<dyn Fn(ArenaVote, &mut Window, &mut App) + 'static>>,
}

impl ModelComparisonSplit {
    pub fn new(
        id: impl Into<ElementId>,
        left: ModelCandidate,
        right: ModelCandidate,
    ) -> Self {
        Self {
            id: id.into(),
            prompt: None,
            left,
            right,
            blind_mode: false,
            controlled_vote: None,
            default_vote: None,
            viewport_height: px(300.0),
            sync_scroll: None,
            sync_mode: None,
            sync_group: None,
            left_scroll: None,
            right_scroll: None,
            disabled: false,
            on_vote: None,
        }
    }

    pub fn prompt(mut self, prompt: impl Into<SharedString>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    pub fn blind_mode(mut self, blind: bool) -> Self {
        self.blind_mode = blind;
        self
    }

    /// Control the active vote (`Some(vote)` or `None` when unvoted).
    pub fn vote(mut self, vote: Option<ArenaVote>) -> Self {
        self.controlled_vote = Some(vote);
        self
    }

    /// Initial vote when operating uncontrolled.
    pub fn default_vote(mut self, vote: ArenaVote) -> Self {
        self.default_vote = Some(vote);
        self
    }

    pub fn viewport_height(mut self, height: Pixels) -> Self {
        self.viewport_height = height.max(px(160.0));
        self
    }

    pub fn sync_scroll(mut self, enabled: bool) -> Self {
        self.sync_scroll = Some(enabled);
        self
    }

    pub fn sync_mode(mut self, mode: ScrollSyncMode) -> Self {
        self.sync_mode = Some(mode);
        self
    }

    pub fn scroll_sync_group(mut self, group: &Entity<ScrollSyncGroup>) -> Self {
        self.sync_group = Some(group.clone());
        self
    }

    pub fn left_scroll(mut self, scroll: &Entity<SmoothScrollState>) -> Self {
        self.left_scroll = Some(scroll.clone());
        self
    }

    pub fn right_scroll(mut self, scroll: &Entity<SmoothScrollState>) -> Self {
        self.right_scroll = Some(scroll.clone());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_vote(
        mut self,
        handler: impl Fn(ArenaVote, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_vote = Some(Arc::new(handler));
        self
    }
}
