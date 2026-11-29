//! Timeline & conversation divider marker matching `shadcn/ui` v4 (`registry/new-york-v4/ui/marker.tsx`).
//!
//! Upstream class spec:
//! - `default`: `flex items-center justify-center py-2 text-xs text-muted-foreground`
//! - `separator`: `flex items-center gap-3 py-2 text-xs text-muted-foreground before:h-px before:flex-1 before:bg-border after:h-px after:flex-1 after:bg-border`
//! - `border`: `separator` with pill-bordered center label (`rounded-full border border-border bg-card px-3 py-0.5 shadow-2xs`)

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MarkerVariant {
    #[default]
    Default,
    Separator,
    Border,
}

#[derive(IntoElement)]
pub struct Marker {
    label: SharedString,
    variant: MarkerVariant,
    icon: Option<Lucide>,
    style: StyleRefinement,
}

impl Marker {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            variant: MarkerVariant::Default,
            icon: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn variant(mut self, variant: MarkerVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }
}

impl Styled for Marker {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Marker {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let inner = div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .when(self.variant == MarkerVariant::Border, |d| {
                d.px_3()
                    .py_0p5()
                    .rounded(theme.radius_full())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.card)
                    .elevation_xs()
            })
            .children(
                self.icon
                    .map(|ic| Icon::new(ic).size(px(12.0)).color(theme.muted_foreground)),
            )
            .child(self.label);

        let root = match self.variant {
            MarkerVariant::Default => div()
                .w_full()
                .py_1p5()
                .flex()
                .items_center()
                .justify_center()
                .child(inner),
            MarkerVariant::Separator | MarkerVariant::Border => div()
                .w_full()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().h(px(1.0)).bg(theme.border))
                .child(inner)
                .child(div().flex_1().h(px(1.0)).bg(theme.border)),
        };

        refine_style(root, &self.style)
    }
}
