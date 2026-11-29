use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::Icon;
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, App, ElementId, FontWeight, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use super::types::{ConfidenceTier, ReviewState, RiskSeverity};

/// Compact semantic badge communicating [`ConfidenceTier`] with both iconography and text (never color alone).
#[derive(IntoElement)]
pub struct ConfidenceBadge {
    tier: ConfidenceTier,
    score_pct: Option<u8>,
    style: StyleRefinement,
}

impl ConfidenceBadge {
    pub fn new(tier: ConfidenceTier) -> Self {
        Self {
            tier,
            score_pct: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn score_pct(mut self, pct: u8) -> Self {
        self.score_pct = Some(pct.min(100));
        self
    }
}

impl Styled for ConfidenceBadge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ConfidenceBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (bg, fg, border) = match self.tier {
            ConfidenceTier::Verified => (
                theme.status_success_surface(),
                theme.status_success(),
                theme.status_success().opacity(0.36),
            ),
            ConfidenceTier::High => (
                theme.status_active_surface(),
                theme.status_active(),
                theme.status_active().opacity(0.36),
            ),
            ConfidenceTier::NeedsReview => (
                theme.status_warning_surface(),
                theme.status_warning(),
                theme.status_warning().opacity(0.38),
            ),
            ConfidenceTier::Unsupported => (
                theme.destructive.opacity(0.14),
                theme.destructive,
                theme.destructive.opacity(0.38),
            ),
        };

        let text: SharedString = match self.score_pct {
            Some(pct) => format!("{} · {pct}%", self.tier.label()).into(),
            None => self.tier.label().into(),
        };

        let root = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded(theme.radius_xs())
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .whitespace_nowrap()
            .child(Icon::new(self.tier.icon()).size(px(11.0)).color(fg))
            .child(text);

        refine_style(root, &self.style)
    }
}

/// Compact semantic badge communicating [`RiskSeverity`].
#[derive(IntoElement)]
pub struct RiskBadge {
    severity: RiskSeverity,
    style: StyleRefinement,
}

impl RiskBadge {
    pub fn new(severity: RiskSeverity) -> Self {
        Self {
            severity,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for RiskBadge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for RiskBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (bg, fg, border) = match self.severity {
            RiskSeverity::Low => (
                theme.surface_sunken(),
                theme.muted_foreground,
                theme.border,
            ),
            RiskSeverity::Medium => (
                theme.status_warning_surface(),
                theme.status_warning(),
                theme.status_warning().opacity(0.38),
            ),
            RiskSeverity::High => (
                theme.destructive.opacity(0.12),
                theme.destructive,
                theme.destructive.opacity(0.36),
            ),
            RiskSeverity::Critical => (
                theme.destructive.opacity(0.22),
                theme.destructive,
                theme.destructive.opacity(0.55),
            ),
        };

        let root = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded(theme.radius_xs())
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .whitespace_nowrap()
            .child(Icon::new(self.severity.icon()).size(px(11.0)).color(fg))
            .child(self.severity.label());

        refine_style(root, &self.style)
    }
}

/// Interactive or read-only human review status pill ([`ReviewState`]).
#[derive(IntoElement)]
pub struct ReviewStatePill {
    id: ElementId,
    state: ReviewState,
    interactive: bool,
    style: StyleRefinement,
    on_change: Option<Arc<dyn Fn(ReviewState, &mut Window, &mut App) + 'static>>,
}

impl ReviewStatePill {
    pub fn new(id: impl Into<ElementId>, state: ReviewState) -> Self {
        Self {
            id: id.into(),
            state,
            interactive: true,
            style: StyleRefinement::default(),
            on_change: None,
        }
    }

    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(ReviewState, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for ReviewStatePill {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ReviewStatePill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let initial = self.state;
        let state_ent = window.use_keyed_state(slot_id(&self.id, "rev_state"), cx, move |_, _| {
            initial
        });
        let cur = *state_ent.read(cx);

        let (bg, fg, border) = match cur {
            ReviewState::Draft => (theme.surface_sunken(), theme.muted_foreground, theme.border),
            ReviewState::AiExtracted => (
                theme.primary.opacity(0.12),
                theme.primary,
                theme.primary.opacity(0.32),
            ),
            ReviewState::InReview => (
                theme.status_warning_surface(),
                theme.status_warning(),
                theme.status_warning().opacity(0.38),
            ),
            ReviewState::Approved => (
                theme.status_success_surface(),
                theme.status_success(),
                theme.status_success().opacity(0.38),
            ),
            ReviewState::Escalated => (
                theme.destructive.opacity(0.14),
                theme.destructive,
                theme.destructive.opacity(0.40),
            ),
        };

        let mut pill = div()
            .id(self.id)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded(theme.radius_full())
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .whitespace_nowrap()
            .child(Icon::new(cur.icon()).size(px(11.0)).color(fg))
            .child(cur.label());

        if self.interactive {
            let ent_click = state_ent.clone();
            let cb = self.on_change;
            pill = pill
                .hover(|s| s.opacity(0.88))
                .on_mouse_down(MouseButton::Left, move |_, win, app| {
                    let next = ent_click.read(app).next_human_state();
                    ent_click.update(app, |s, cx_notify| {
                        *s = next;
                        cx_notify.notify();
                    });
                    if let Some(ref handler) = cb {
                        handler(next, win, app);
                    }
                });
        }

        refine_style(pill, &self.style)
    }
}
