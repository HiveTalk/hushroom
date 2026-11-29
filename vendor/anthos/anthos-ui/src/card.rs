//! Card container matching `shadcn/ui` v4 (`registry/new-york-v4/ui/card.tsx`), extended
//! with workstation [`CardDensity`] modes for crisp multi-pane desktop panels.
//!
//! Upstream class spec:
//! - Editorial (default): `bg-card text-card-foreground flex flex-col gap-6 rounded-xl border py-6 shadow-sm`
//! - Compact: `bg-card text-card-foreground flex flex-col gap-2.5 rounded-lg border p-3.5`
//! - Flush: `bg-card text-card-foreground flex flex-col gap-0 rounded-lg border p-0`

use anthos_core::{raised_shadow, refine_style, ActiveTheme, Space, StyledExt};
use crate::layout::{current_surface_context, SurfaceParentCtx, SurfaceScope};
use gpui::{
    div, prelude::*, AnyElement, App, FontWeight, IntoElement, ParentElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CardDensity {
    #[default]
    Editorial,
    Compact,
    Flush,
}

#[derive(IntoElement)]
pub struct Card {
    style: StyleRefinement,
    title: Option<SharedString>,
    description: Option<SharedString>,
    header_action: Option<AnyElement>,
    density: CardDensity,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

impl Card {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            title: None,
            description: None,
            header_action: None,
            density: CardDensity::Editorial,
            children: Vec::new(),
            footer: None,
        }
    }

    pub fn compact() -> Self {
        Self::new().density(CardDensity::Compact)
    }

    pub fn density(mut self, density: CardDensity) -> Self {
        self.density = density;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn header_action(mut self, action: impl IntoElement) -> Self {
        self.header_action = Some(action.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl Styled for Card {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_editorial = self.density == CardDensity::Editorial;
        let is_compact = self.density == CardDensity::Compact;
        let parent_ctx = current_surface_context();
        let nested_in_card = parent_ctx.is_some_and(|p| p.inside_card);

        let pad_px = match self.density {
            CardDensity::Editorial => theme.space(Space::Xl),
            CardDensity::Compact => theme.space(Space::Md),
            CardDensity::Flush => theme.space(Space::None),
        };

        let radius = if let Some(p) = parent_ctx {
            theme.concentric_radius(p.outer_radius, p.outer_pad)
        } else if is_editorial {
            theme.control_radius(theme.radius_xl())
        } else {
            theme.control_radius(theme.radius_lg())
        };

        let eff_border = theme.effective_border();
        let mut root = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(if nested_in_card {
                theme.background
            } else {
                theme.card_surface_bg()
            })
            .border_1()
            .border_color(if nested_in_card {
                eff_border.opacity((eff_border.a * 0.75).clamp(0.0, 1.0))
            } else {
                eff_border
            })
            .rounded(radius);

        root = match self.density {
            CardDensity::Editorial => root
                .when(!nested_in_card && theme.profile.shadow_strength() > 0.0, |d| {
                    d.shadow(raised_shadow())
                })
                .p(pad_px)
                .gap(theme.space(Space::Lg)),
            CardDensity::Compact => root.p(pad_px).gap(theme.space(Space::Sm)),
            CardDensity::Flush => root.p_0().gap_0(),
        };

        let has_header =
            self.title.is_some() || self.description.is_some() || self.header_action.is_some();

        let out = root.when(has_header, |this| {
            let mut text_col = div().flex_1().min_w_0().flex().flex_col().gap_1();
            if let Some(t) = self.title {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(is_editorial, |d| d.text_lg())
                        .when(!is_editorial, |d| d.text_sm())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.card_foreground)
                        .child(t),
                );
            }
            if let Some(desc) = self.description {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(is_editorial, |d| d.text_sm())
                        .when(!is_editorial, |d| d.text_xs())
                        .text_color(theme.muted_foreground)
                        .child(desc),
                );
            }

            let mut hdr_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .justify_between()
                .gap_2p5()
                .when(self.density == CardDensity::Flush, |d| {
                    d.rounded_t_inner(radius)
                        .px_3p5()
                        .py_2p5()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.sidebar.opacity(0.45))
                })
                .child(text_col);

            if let Some(act) = self.header_action {
                hdr_row = hdr_row.child(div().flex_shrink_0().child(act));
            }
            this.child(hdr_row)
        });

        let scoped_children = SurfaceScope::new(
            SurfaceParentCtx {
                outer_radius: radius,
                outer_pad: pad_px,
                inside_card: true,
            },
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(if is_editorial {
                    theme.space(Space::Lg)
                } else if is_compact {
                    theme.space(Space::Sm)
                } else {
                    theme.space(Space::None)
                })
                .children(self.children),
        );

        let out = out
            .child(scoped_children)
            .when_some(self.footer, |d, f| {
            d.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when(is_editorial, |el| el.pt_2())
                    .when(is_compact, |el| el.pt_1p5())
                    .when(self.density == CardDensity::Flush, |el| {
                        el.rounded_b_inner(radius)
                            .px_3p5()
                            .py_2()
                            .border_t_1()
                            .border_color(theme.border)
                    })
                    .child(f),
            )
        });

        refine_style(out, &self.style)
    }
}
