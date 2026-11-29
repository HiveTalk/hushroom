//! Native 240Hz GPU Epistemic Trust & Provenance Primitives (`anthos-ui::trust_atoms`).
//!
//! Enforces honest AI interfaces where **model confidence is never conflated with proof**:
//! - [`ConfidenceBadge`] (`Verified` | `High` | `NeedsReview` | `Unsupported`)
//! - [`RiskBadge`] (`Low` | `Medium` | `High` | `Critical`)
//! - [`ReviewStatePill`] (`Draft` | `AiExtracted` | `InReview` | `Approved` | `Escalated`, with
//!   optional human-in-the-loop click-to-advance ownership state)
//! - [`SourceHighlight`] (token-backed provenance excerpt block)
//! - [`CitationChip`] (tabular-mono citation pill tethered via [`HoverCard`] / [`Popper`] Anchor
//!   Positioning to reveal a floating [`SourceHighlight`] card on hover)

mod badges;
mod types;

pub use badges::{ConfidenceBadge, ReviewStatePill, RiskBadge};
pub use types::{ConfidenceTier, ReviewState, RiskSeverity};

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{Align, Side};
use gpui::{
    div, prelude::*, px, App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

use crate::hover_card::HoverCard;

/// Token-backed source passage card highlighting verbatim supporting evidence for an AI claim.
#[derive(IntoElement)]
pub struct SourceHighlight {
    source_title: SharedString,
    locator: SharedString,
    excerpt: SharedString,
    style: StyleRefinement,
}

impl SourceHighlight {
    pub fn new(
        source_title: impl Into<SharedString>,
        locator: impl Into<SharedString>,
        excerpt: impl Into<SharedString>,
    ) -> Self {
        Self {
            source_title: source_title.into(),
            locator: locator.into(),
            excerpt: excerpt.into(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for SourceHighlight {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SourceHighlight {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Icon::new(Lucide::BookOpen)
                                    .size(px(11.5))
                                    .color(theme.status_active()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child(self.source_title),
                            ),
                    )
                    .when(!self.locator.is_empty(), |d| {
                        d.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(theme.radius_xs())
                                .bg(theme.muted)
                                .text_size(px(10.0))
                                .font_family(theme.font_mono.clone())
                                .text_color(theme.muted_foreground)
                                .child(self.locator),
                        )
                    }),
            )
            .when(!self.excerpt.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("“{}”", self.excerpt)),
                )
            });

        let root = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_stretch()
            .gap_2p5()
            .p_2p5()
            .rounded(theme.radius_sm())
            .bg(theme.surface_sunken())
            .child(
                div()
                    .w(px(3.0))
                    .flex_shrink_0()
                    .rounded(theme.radius_full())
                    .bg(theme.status_active()),
            )
            .child(body);

        refine_style(root, &self.style)
    }
}

/// Tabular-mono citation chip tethered via [`HoverCard`] (`Popper` Anchor Positioning) to display
/// its verbatim [`SourceHighlight`] passage without leaving the active Stage pane.
#[derive(IntoElement)]
pub struct CitationChip {
    id: ElementId,
    index: Option<usize>,
    source_title: SharedString,
    locator: SharedString,
    excerpt: SharedString,
    style: StyleRefinement,
}

impl CitationChip {
    pub fn new(
        id: impl Into<ElementId>,
        source_title: impl Into<SharedString>,
        locator: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            index: None,
            source_title: source_title.into(),
            locator: locator.into(),
            excerpt: SharedString::default(),
            style: StyleRefinement::default(),
        }
    }

    pub fn index(mut self, index: usize) -> Self {
        self.index = Some(index);
        self
    }

    pub fn excerpt(mut self, excerpt: impl Into<SharedString>) -> Self {
        self.excerpt = excerpt.into();
        self
    }
}

impl Styled for CitationChip {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for CitationChip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let short_label: SharedString = match (self.index, self.locator.is_empty()) {
            (Some(i), false) => format!("[{i}] {}", self.locator).into(),
            (Some(i), true) => format!("[{i}] {}", self.source_title).into(),
            (None, false) => format!("{} · {}", self.source_title, self.locator).into(),
            (None, true) => self.source_title.clone(),
        };

        let pill = refine_style(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .px_2()
                .py_0p5()
                .rounded(theme.radius_xs())
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface_sunken())
                .hover(|s| s.border_color(theme.status_active()))
                .text_size(px(10.5))
                .font_family(theme.font_mono.clone())
                .text_color(theme.foreground)
                .whitespace_nowrap()
                .child(
                    Icon::new(Lucide::BookOpen)
                        .size(px(10.5))
                        .color(theme.status_active()),
                )
                .child(short_label),
            &self.style,
        );

        if self.excerpt.is_empty() {
            return pill.into_any_element();
        }

        HoverCard::new(self.id)
            .side(Side::Top)
            .align(Align::Start)
            .width(px(320.0))
            .trigger(pill)
            .content(SourceHighlight::new(
                self.source_title,
                self.locator,
                self.excerpt,
            ))
            .into_any_element()
    }
}
