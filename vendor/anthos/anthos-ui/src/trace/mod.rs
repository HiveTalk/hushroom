//! Agentic reasoning chain & tool-call timeline matching `shadcn/ui` v4 (`registry/bases/radix/ui/trace.tsx`).
//!
//! Upstream class spec:
//! - `Trace`: `flex flex-col gap-0 text-sm`
//! - `TraceLine`: `relative flex gap-3 pb-3 last:pb-0` with vertical `w-px bg-border` connector
//! - `TraceCollapsible`: `rounded-xl border border-border bg-card/60 overflow-hidden` expandable reasoning & tool log

mod collapsible;

pub use collapsible::TraceCollapsible;

use anthos_core::ActiveTheme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, Window,
};

use crate::spinner::{Spinner, SpinnerSize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TraceStatus {
    #[default]
    Done,
    Running,
    Pending,
    Error,
}

pub struct TraceStep {
    title: SharedString,
    detail: Option<SharedString>,
    duration: Option<SharedString>,
    status: TraceStatus,
    icon: Option<Lucide>,
    body: Option<AnyElement>,
}

impl TraceStep {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            detail: None,
            duration: None,
            status: TraceStatus::Done,
            icon: None,
            body: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn duration(mut self, duration: impl Into<SharedString>) -> Self {
        self.duration = Some(duration.into());
        self
    }

    pub fn status(mut self, status: TraceStatus) -> Self {
        self.status = status;
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn body(mut self, element: impl IntoElement) -> Self {
        self.body = Some(element.into_any_element());
        self
    }
}

#[derive(IntoElement)]
pub struct Trace {
    id: ElementId,
    steps: Vec<TraceStep>,
    style: gpui::StyleRefinement,
}

impl Trace {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            steps: Vec::new(),
            style: gpui::StyleRefinement::default(),
        }
    }

    pub fn step(mut self, step: TraceStep) -> Self {
        self.steps.push(step);
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = TraceStep>) -> Self {
        self.steps.extend(steps);
        self
    }
}

impl gpui::Styled for Trace {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Trace {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.steps.len();

        let root = div()
            .id(self.id.clone())
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(self.steps.into_iter().enumerate().map(|(idx, step)| {
                let is_last = idx + 1 == total;
                let spin_id = child_id(&self.id, "tr_spin", idx);

                let marker: AnyElement = match step.status {
                    TraceStatus::Running => Spinner::new(spin_id)
                        .size(SpinnerSize::Sm)
                        .into_any_element(),
                    TraceStatus::Done => Icon::new(step.icon.unwrap_or(Lucide::CheckCircle2))
                        .size(px(14.0))
                        .color(theme.chart[1])
                        .into_any_element(),
                    TraceStatus::Error => Icon::new(step.icon.unwrap_or(Lucide::AlertCircle))
                        .size(px(14.0))
                        .color(theme.destructive)
                        .into_any_element(),
                    TraceStatus::Pending => div()
                        .size(px(8.0))
                        .rounded(theme.radius_full())
                        .border_1()
                        .border_color(theme.muted_foreground.opacity(0.6))
                        .into_any_element(),
                };

                let rail = div()
                    .w(px(18.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(marker),
                    )
                    .when(!is_last, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_h(px(14.0))
                                .w(px(1.0))
                                .bg(theme.border),
                        )
                    });

                let title_color = match step.status {
                    TraceStatus::Pending => theme.muted_foreground,
                    TraceStatus::Error => theme.destructive,
                    _ => theme.foreground,
                };

                let head_row = div()
                    .w_full()
                    .min_w_0()
                    .flex()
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
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(title_color)
                                    .child(step.title),
                            )
                            .children(step.detail.map(|det| {
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(theme.radius_xs())
                                    .bg(theme.muted.opacity(0.7))
                                    .font_family(theme.font_mono.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(det)
                            })),
                    )
                    .children(step.duration.map(|dur| {
                        div()
                            .flex_shrink_0()
                            .font_family(theme.font_mono.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(dur)
                    }));

                div()
                    .id(child_id(&self.id, "tr_step", idx))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_stretch()
                    .gap_2p5()
                    .child(rail)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(!is_last, |d| d.pb_3())
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(head_row)
                            .children(step.body),
                    )
            }));

        anthos_core::refine_style(root, &self.style)
    }
}
