//! Chat message bubble & emoji reactions matching `shadcn/ui` v4 (`registry/new-york-v4/ui/bubble.tsx`).

mod group;

pub use group::{BubbleGroup, BubbleReaction, BubbleReactions};

use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BubbleVariant {
    #[default]
    Default,
    Secondary,
    Muted,
    Tinted,
    Outline,
    Ghost,
    Destructive,
}

#[derive(IntoElement)]
pub struct Bubble {
    id: ElementId,
    variant: BubbleVariant,
    max_width: Option<Pixels>,
    reply_quote: Option<(SharedString, SharedString)>,
    children: Vec<AnyElement>,
    reactions: Option<BubbleReactions>,
    style: StyleRefinement,
}

impl Bubble {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            variant: BubbleVariant::Muted,
            max_width: None,
            reply_quote: None,
            children: Vec::new(),
            reactions: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        let s: SharedString = text.into();
        Self::new(id).child(s)
    }

    pub fn variant(mut self, variant: BubbleVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn max_w(mut self, width: Pixels) -> Self {
        self.max_width = Some(width);
        self
    }

    /// Render an inline quoted message header inside the bubble (peer-to-peer reply chains).
    pub fn reply_to(
        mut self,
        author: impl Into<SharedString>,
        excerpt: impl Into<SharedString>,
    ) -> Self {
        self.reply_quote = Some((author.into(), excerpt.into()));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn reactions(mut self, reactions: BubbleReactions) -> Self {
        self.reactions = Some(reactions);
        self
    }
}

impl ParentElement for Bubble {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for Bubble {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Bubble {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_ghost = self.variant == BubbleVariant::Ghost;
        let is_primary = self.variant == BubbleVariant::Default;

        let quote_block = self.reply_quote.map(|(author, excerpt)| {
            let accent = if is_primary {
                theme.primary_foreground.opacity(0.65)
            } else {
                theme.primary
            };
            div()
                .w_full()
                .min_w_0()
                .mb_1p5()
                .px_2()
                .py_1()
                .rounded(theme.radius_xs())
                .bg(if is_primary {
                    theme.primary_foreground.opacity(0.12)
                } else {
                    theme.background.opacity(0.55)
                })
                .flex()
                .items_stretch()
                .gap_2()
                .child(
                    div()
                        .w(px(3.0))
                        .flex_shrink_0()
                        .rounded(theme.radius_full())
                        .bg(accent),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(author),
                        )
                        .child(div().text_xs().opacity(0.82).child(excerpt)),
                )
        });

        let mut surface = div()
            .id(self.id)
            .when_some(self.max_width, |d, mw| d.max_w(mw))
            .text_sm()
            .line_height(px(21.0))
            .flex()
            .flex_col()
            .gap_1p5();

        surface = if is_ghost {
            surface.w_full().min_w_0().text_color(theme.foreground)
        } else {
            let base = surface.px_3p5().py_2p5().rounded(theme.radius_xl());
            match self.variant {
                BubbleVariant::Default => base
                    .bg(theme.primary)
                    .text_color(theme.primary_foreground),
                BubbleVariant::Secondary => base
                    .bg(theme.secondary)
                    .text_color(theme.secondary_foreground),
                BubbleVariant::Muted => base.bg(theme.muted).text_color(theme.foreground),
                BubbleVariant::Tinted => base
                    .bg(theme.primary.opacity(0.13))
                    .border_1()
                    .border_color(theme.primary.opacity(0.28))
                    .text_color(theme.foreground),
                BubbleVariant::Outline => base
                    .bg(theme.card)
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.foreground),
                BubbleVariant::Destructive => base
                    .bg(theme.destructive.opacity(0.12))
                    .border_1()
                    .border_color(theme.destructive.opacity(0.45))
                    .text_color(theme.destructive),
                BubbleVariant::Ghost => base,
            }
        };

        surface = refine_style(
            surface.children(quote_block).children(self.children),
            &self.style,
        );

        if let Some(rxns) = self.reactions {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(surface)
                .child(rxns)
                .into_any_element()
        } else {
            surface.into_any_element()
        }
    }
}
