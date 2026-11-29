use std::sync::Arc;

use anthos_core::ActiveTheme;
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, Window,
};

use crate::spinner::{Spinner, SpinnerSize};

/// Collapsible agent reasoning & tool-execution card (`Controllable<bool>`).
#[derive(IntoElement)]
pub struct TraceCollapsible {
    id: ElementId,
    summary: SharedString,
    badge: Option<SharedString>,
    running: bool,
    open: Option<bool>,
    default_open: bool,
    style: gpui::StyleRefinement,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    children: Vec<AnyElement>,
}

impl TraceCollapsible {
    pub fn new(id: impl Into<ElementId>, summary: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            summary: summary.into(),
            badge: None,
            running: false,
            open: None,
            default_open: false,
            style: gpui::StyleRefinement::default(),
            on_open_change: None,
            children: Vec::new(),
        }
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn running(mut self, running: bool) -> Self {
        self.running = running;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl gpui::ParentElement for TraceCollapsible {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl gpui::Styled for TraceCollapsible {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TraceCollapsible {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let is_open = state.get();
        let emit = state.emitter(self.on_open_change);
        let next_open = !is_open;
        let trig_id = slot_id(&self.id, "trigger");
        let spin_id = slot_id(&self.id, "hdr_spin");

        let lead_icon: AnyElement = if self.running {
            Spinner::new(spin_id).size(SpinnerSize::Sm).into_any_element()
        } else {
            Icon::new(Lucide::Sparkles)
                .size(px(13.0))
                .color(theme.primary)
                .into_any_element()
        };

        let header = div()
            .id(trig_id)
            .w_full()
            .px_3()
            .py_2()
            .hover(|s| s.bg(theme.accent.opacity(0.5)))
            .on_click(move |_, win, app| emit(next_open, win, app))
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
                    .child(lead_icon)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(self.summary),
                    )
                    .children(self.badge.map(|b| {
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(theme.radius_xs())
                            .bg(theme.muted)
                            .font_family(theme.font_mono.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(b)
                    })),
            )
            .child(
                Icon::new(if is_open {
                    Lucide::ChevronUp
                } else {
                    Lucide::ChevronDown
                })
                .size(px(13.0))
                .color(theme.muted_foreground),
            );

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(theme.border)
            .bg(theme.card.opacity(0.75))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .when(is_open, |d| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .p_3()
                        .border_t_1()
                        .border_color(theme.border.opacity(0.75))
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .children(self.children),
                )
            });

        anthos_core::refine_style(root, &self.style)
    }
}
