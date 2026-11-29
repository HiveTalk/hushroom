//! Vertical audit & activity timeline matching `shadcn/ui` v4 design tokens.

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::badge::{Badge, BadgeVariant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimelineTone {
    #[default]
    Default,
    Primary,
    Success,
    Warning,
    Destructive,
}

#[derive(Clone, Debug)]
pub struct TimelineItem {
    pub title: SharedString,
    pub timestamp: Option<SharedString>,
    pub description: Option<SharedString>,
    pub icon: Option<Lucide>,
    pub tone: TimelineTone,
    pub badge: Option<SharedString>,
}

impl TimelineItem {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            timestamp: None,
            description: None,
            icon: None,
            tone: TimelineTone::Default,
            badge: None,
        }
    }

    pub fn timestamp(mut self, timestamp: impl Into<SharedString>) -> Self {
        self.timestamp = Some(timestamp.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn tone(mut self, tone: TimelineTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }
}

#[derive(IntoElement)]
pub struct Timeline {
    id: ElementId,
    items: Vec<TimelineItem>,
    style: StyleRefinement,
}

impl Timeline {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn item(mut self, item: TimelineItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = TimelineItem>) -> Self {
        self.items.extend(items);
        self
    }
}

impl Styled for Timeline {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Timeline {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.items.len();
        let root_id = self.id.clone();

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(self.items.into_iter().enumerate().map(|(idx, entry)| {
                let is_last = idx + 1 == total;
                let row_id = child_id(&root_id, "tl_item", idx);

                let (node_bg, node_border, node_fg, badge_variant) = match entry.tone {
                    TimelineTone::Default => (
                        theme.muted.opacity(0.65),
                        theme.border,
                        theme.muted_foreground,
                        BadgeVariant::Outline,
                    ),
                    TimelineTone::Primary => (
                        theme.status_active_surface(),
                        theme.status_active().opacity(0.40),
                        theme.status_active(),
                        BadgeVariant::Active,
                    ),
                    TimelineTone::Success => (
                        theme.status_success_surface(),
                        theme.status_success().opacity(0.40),
                        theme.status_success(),
                        BadgeVariant::Success,
                    ),
                    TimelineTone::Warning => (
                        theme.status_warning_surface(),
                        theme.status_warning().opacity(0.42),
                        theme.status_warning(),
                        BadgeVariant::Warning,
                    ),
                    TimelineTone::Destructive => (
                        theme.destructive.opacity(0.15),
                        theme.destructive.opacity(0.45),
                        theme.destructive,
                        BadgeVariant::Destructive,
                    ),
                };

                let marker_inner: AnyElement = match entry.icon {
                    Some(ic) => Icon::new(ic).size(px(14.0)).color(node_fg).into_any_element(),
                    None => div()
                        .size(px(8.0))
                        .rounded(theme.radius_full())
                        .bg(node_fg)
                        .into_any_element(),
                };

                let rail = div()
                    .w(px(28.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .size(px(28.0))
                            .rounded(theme.radius_full())
                            .bg(node_bg)
                            .border_1()
                            .border_color(node_border)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(marker_inner),
                    )
                    .when(!is_last, |d| {
                        d.child(div().flex_1().min_h(px(20.0)).w(px(1.0)).bg(theme.border))
                    });

                let content = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when(!is_last, |d| d.pb_6())
                    .child(
                        div()
                            .w_full()
                            .min_h(px(28.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(entry.title),
                                    )
                                    .children(
                                        entry
                                            .badge
                                            .map(|b| Badge::new(b).variant(badge_variant)),
                                    ),
                            )
                            .children(entry.timestamp.map(|ts| {
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_family(theme.font_mono.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(ts)
                            })),
                    )
                    .children(entry.description.map(|desc| {
                        div()
                            .mt_1()
                            .text_sm()
                            .line_height(px(20.0))
                            .text_color(theme.muted_foreground)
                            .child(desc)
                    }));

                div().id(row_id).w_full().min_w_0().flex().gap_3().child(rail).child(content)
            }));

        refine_style(root, &self.style)
    }
}
