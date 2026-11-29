use std::sync::Arc;
use std::time::{Duration, Instant};

use anthos_core::{motion, Theme};
use anthos_icons::Lucide;
use gpui::{px, App, ElementId, Hsla, IntoElement, Pixels, SharedString, Window};

pub(super) const CURSOR_TWEEN_DURATION: Duration = Duration::from_millis(220);
pub(super) const POS_EPSILON: f32 = 0.0005;

/// Distinguishes human collaborators from autonomous AI worker peers on a shared surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PeerKind {
    /// Human teammate cursor.
    #[default]
    Human,
    /// Autonomous AI agent / subagent worker cursor.
    Agent,
}

impl PeerKind {
    pub const ALL: [PeerKind; 2] = [Self::Human, Self::Agent];

    /// Short display label (`"Human"` or `"Agent"`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Human => "Human",
            Self::Agent => "Agent",
        }
    }

    /// True when the peer is an autonomous AI worker.
    pub const fn is_agent(self) -> bool {
        matches!(self, Self::Agent)
    }

    /// Semantic Lucide badge icon (`User` for human peers, `Sparkles` for AI agents).
    pub const fn icon(self) -> Lucide {
        match self {
            Self::Human => Lucide::User,
            Self::Agent => Lucide::Sparkles,
        }
    }
}

/// Clamps a normalized `(x, y)` coordinate pair into `([0.0, 1.0], [0.0, 1.0])`,
/// sanitizing `NaN` to `0.0`.
#[inline]
pub fn clamp_norm_point(pt: (f32, f32)) -> (f32, f32) {
    let clean = |v: f32| -> f32 {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(0.0, 1.0)
        }
    };
    (clean(pt.0), clean(pt.1))
}

/// Linearly interpolates between two normalized stage coordinates `from` and `to` at
/// progress `t` (clamped to `[0.0, 1.0]`), returning a clamped normalized point.
#[inline]
pub fn lerp_cursor_pos(from: (f32, f32), to: (f32, f32), t: f32) -> (f32, f32) {
    let (fx, fy) = clamp_norm_point(from);
    let (tx, ty) = clamp_norm_point(to);
    let alpha = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    clamp_norm_point((fx + (tx - fx) * alpha, fy + (ty - fy) * alpha))
}

/// Clamps a normalized `(x, y, w, h)` selection rectangle so it stays strictly inside `0.0..=1.0`.
#[inline]
pub fn clamp_norm_rect(rect: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (x, y) = clamp_norm_point((rect.0, rect.1));
    let w = if rect.2.is_finite() {
        rect.2.max(0.0).min(1.0 - x)
    } else {
        0.0
    };
    let h = if rect.3.is_finite() {
        rect.3.max(0.0).min(1.0 - y)
    } else {
        0.0
    };
    (x, y, w, h)
}

/// State of a single remote human or AI collaborator cursor on a [`RemoteCursorStage`].
#[derive(Clone, Debug, PartialEq)]
pub struct RemotePeerCursor {
    pub id: SharedString,
    pub name: SharedString,
    pub role_or_model: SharedString,
    pub kind: PeerKind,
    /// Normalized `(x, y)` coordinates in `[0.0, 1.0]` across the stage.
    pub position_norm: (f32, f32),
    /// Index into `theme.chart[0..5]` (`slot % 5`) for deterministic peer color assignment.
    pub color_slot: usize,
    /// Optional live activity callout (`"Refactoring token_cost.rs..."`).
    pub status_text: Option<SharedString>,
    /// Optional normalized `(x, y, width, height)` selection highlight region.
    pub selection_norm: Option<(f32, f32, f32, f32)>,
}

impl RemotePeerCursor {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        role_or_model: impl Into<SharedString>,
        kind: PeerKind,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            role_or_model: role_or_model.into(),
            kind,
            position_norm: (0.5, 0.5),
            color_slot: 0,
            status_text: None,
            selection_norm: None,
        }
    }

    /// Sets the normalized `(x, y)` cursor target coordinate in `0.0..=1.0`.
    pub fn position(mut self, x: f32, y: f32) -> Self {
        self.position_norm = clamp_norm_point((x, y));
        self
    }

    /// Assigns the semantic chart palette slot (`theme.chart[color_slot % 5]`).
    pub fn color_slot(mut self, slot: usize) -> Self {
        self.color_slot = slot;
        self
    }

    /// Sets an optional live activity status subtitle on the floating cursor pill.
    pub fn status_text(mut self, text: impl Into<SharedString>) -> Self {
        self.status_text = Some(text.into());
        self
    }

    /// Sets an optional normalized `(x, y, width, height)` selection highlight box.
    pub fn selection(mut self, x: f32, y: f32, w: f32, h: f32) -> Self {
        self.selection_norm = Some(clamp_norm_rect((x, y, w, h)));
        self
    }

    pub(super) fn resolve_accent(&self, theme: &Theme) -> Hsla {
        theme.chart[self.color_slot % theme.chart.len()]
    }
}

#[derive(Clone, Copy)]
pub(super) struct CursorTween {
    pub(super) from: (f32, f32),
    pub(super) to: (f32, f32),
    pub(super) started_at: Instant,
}

impl CursorTween {
    pub(super) fn settled(pos: (f32, f32), now: Instant) -> Self {
        let clamped = clamp_norm_point(pos);
        Self {
            from: clamped,
            to: clamped,
            started_at: now.checked_sub(CURSOR_TWEEN_DURATION).unwrap_or(now),
        }
    }

    pub(super) fn sample(&self, now: Instant) -> ((f32, f32), bool) {
        let dx = (self.to.0 - self.from.0).abs();
        let dy = (self.to.1 - self.from.1).abs();
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= CURSOR_TWEEN_DURATION || (dx <= POS_EPSILON && dy <= POS_EPSILON) {
            (self.to, false)
        } else {
            let raw_t = elapsed.as_secs_f32() / CURSOR_TWEEN_DURATION.as_secs_f32();
            let eased = motion::ease_out_cubic(raw_t);
            (lerp_cursor_pos(self.from, self.to, eased), true)
        }
    }
}

pub(super) type StageClickCallback = Arc<dyn Fn((f32, f32), &mut Window, &mut App) + 'static>;

/// Bounded multiplayer canvas stage rendering smooth-interpolated peer selections,
/// vector pointer darts, and floating collaborator / agent name pills.
#[derive(IntoElement)]
pub struct RemoteCursorStage {
    pub(super) id: ElementId,
    pub(super) peers: Vec<RemotePeerCursor>,
    pub(super) height: Pixels,
    pub(super) title: Option<SharedString>,
    pub(super) subtitle: Option<SharedString>,
    pub(super) backdrop: Option<gpui::AnyElement>,
    pub(super) on_stage_click: Option<StageClickCallback>,
}

impl RemoteCursorStage {
    pub fn new(id: impl Into<ElementId>, peers: impl Into<Vec<RemotePeerCursor>>) -> Self {
        Self {
            id: id.into(),
            peers: peers.into(),
            height: px(280.0),
            title: None,
            subtitle: None,
            backdrop: None,
            on_stage_click: None,
        }
    }

    /// Sets the interactive stage viewport height (default `280px`).
    pub fn height(mut self, height: impl Into<Pixels>) -> Self {
        self.height = height.into();
        self
    }

    /// Optional workspace document / file header title above the collaborative stage.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Optional right-aligned header hint (e.g. `"Click stage to summon agent"`).
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Custom workspace content rendered underneath the multiplayer cursor overlay.
    pub fn backdrop(mut self, content: impl IntoElement) -> Self {
        self.backdrop = Some(content.into_any_element());
        self
    }

    /// Invoked with normalized `(x, y)` in `[0.0, 1.0]` when the user clicks inside the stage.
    pub fn on_stage_click(
        mut self,
        handler: impl Fn((f32, f32), &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stage_click = Some(Arc::new(handler));
        self
    }
}
