//! Badge matching `shadcn/ui` v4 (`registry/new-york-v4/ui/badge.tsx`), extended with
//! semantic telemetry & monospace variants (`Success`, `Warning`, `Active`, `Mono`).
//!
//! Upstream class spec:
//! `inline-flex items-center justify-center rounded-md border px-2 py-0.5 text-xs font-medium w-fit whitespace-nowrap shrink-0`

use anthos_core::{refine_style, ActiveTheme};
use anthos_primitives::{ControlSize, Sizable};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BadgeVariant {
    #[default]
    Default,
    Secondary,
    Outline,
    Destructive,
    /// Verified / passing evidence / clean working tree.
    Success,
    /// Human-in-the-Loop `WaitingApproval` / caution / dirty buffer.
    Warning,
    /// Live streaming turn / active DAG wave / online peer.
    Active,
    /// Tabular monospace key, git `tree_hash`, port type, or `AgentScopeMask` chip.
    Mono,
}

#[derive(IntoElement)]
pub struct Badge {
    style: StyleRefinement,
    label: SharedString,
    variant: BadgeVariant,
    size: ControlSize,
    dot: bool,
}

impl Badge {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            label: label.into(),
            variant: BadgeVariant::Default,
            size: ControlSize::Md,
            dot: false,
        }
    }

    pub fn mono(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(BadgeVariant::Mono)
    }

    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn dot(mut self, show_dot: bool) -> Self {
        self.dot = show_dot;
        self
    }
}

impl Styled for Badge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Badge {
    fn with_control_size(self, size: ControlSize) -> Self {
        self.size(size)
    }
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let transparent = gpui::transparent_black();

        let (bg, fg, border, dot_color) = match self.variant {
            BadgeVariant::Default => (
                theme.primary,
                theme.primary_foreground,
                transparent,
                theme.primary_foreground,
            ),
            BadgeVariant::Secondary => (
                theme.secondary,
                theme.secondary_foreground,
                transparent,
                theme.secondary_foreground,
            ),
            BadgeVariant::Outline => (
                transparent,
                theme.foreground,
                theme.border,
                theme.muted_foreground,
            ),
            BadgeVariant::Destructive => (
                theme.destructive_surface(),
                theme.destructive_foreground,
                transparent,
                theme.destructive_foreground,
            ),
            BadgeVariant::Success => (
                theme.status_success_surface(),
                theme.status_success(),
                theme.status_success().opacity(0.35),
                theme.status_success(),
            ),
            BadgeVariant::Warning => (
                theme.status_warning_surface(),
                theme.status_warning(),
                theme.status_warning().opacity(0.38),
                theme.status_warning(),
            ),
            BadgeVariant::Active => (
                theme.status_active_surface(),
                theme.status_active(),
                theme.status_active().opacity(0.35),
                theme.status_active(),
            ),
            BadgeVariant::Mono => (
                theme.surface_sunken(),
                theme.muted_foreground,
                theme.border,
                theme.status_active(),
            ),
        };

        let (pad_x, pad_y, font_px) = match self.size {
            ControlSize::Xs => (px(6.0), px(1.0), px(10.5)),
            ControlSize::Sm => (px(7.0), px(1.5), px(11.0)),
            ControlSize::Md => (px(8.0), px(2.0), px(12.0)),
            ControlSize::Lg => (px(10.0), px(3.0), px(13.0)),
        };

        let root = div()
            .flex()
            .flex_shrink_0()
            .max_w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .items_center()
            .justify_center()
            .gap_1p5()
            .px(pad_x)
            .py(pad_y)
            .rounded(theme.radius_sm())
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_size(font_px)
            .font_weight(FontWeight::MEDIUM)
            .when(self.variant == BadgeVariant::Mono, |d| {
                d.font_family(theme.font_mono.clone())
            })
            .text_color(fg)
            .when(self.dot, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .size(px(6.0))
                        .rounded(theme.radius_full())
                        .bg(dot_color),
                )
            })
            .child(div().min_w_0().truncate().child(self.label));

        let caller_sized = self.style.size.width.is_some() || self.style.flex_grow.is_some();
        let pill = refine_style(root, &self.style);
        if caller_sized {
            pill.into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .max_w_full()
                .child(pill)
                .into_any_element()
        }
    }
}
