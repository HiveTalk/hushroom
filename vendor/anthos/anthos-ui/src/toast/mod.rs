//! Toast / Sonner notification system matching `shadcn/ui` v4 (`registry/new-york-v4/ui/sonner.tsx`).
//!
//! Provides stackable notifications with automatic countdown dismissal,
//! pause-on-hover, smooth [`Presence`] entrance animation, action buttons (`"Undo"`),
//! and `R1`-isolated entity invalidation via [`ToastHostView`].

mod store;

pub use store::{
    toast, toast_action, toast_error, toast_info, toast_success, ToastAction, ToastData,
    ToastStore, ToastVariant,
};

use std::sync::Arc;

use anthos_base::resolve_viewport;
use anthos_core::{motion, refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, DockCorner, ViewportDock};
use gpui::{
    div, prelude::*, px, Animation, AnimationExt, App, Context, ElementId, IntoElement, Render,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Toast {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    variant: ToastVariant,
    action: Option<ToastAction>,
    style: StyleRefinement,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Toast {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            variant: ToastVariant::Default,
            action: None,
            style: StyleRefinement::default(),
            on_close: None,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn variant(mut self, variant: ToastVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(ToastAction {
            label: label.into(),
            on_click: Arc::new(handler),
        });
        self
    }

    pub fn action_data(mut self, action: ToastAction) -> Self {
        self.action = Some(action);
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }
}

impl Styled for Toast {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Toast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on_close = self.on_close;
        let close_after_action = on_close.clone();

        let icon = match self.variant {
            ToastVariant::Default => None,
            ToastVariant::Success => Some((Lucide::Check, theme.chart[1])),
            ToastVariant::Destructive => Some((Lucide::AlertCircle, theme.destructive)),
            ToastVariant::Info => Some((Lucide::Info, theme.muted_foreground)),
        };

        let anim_id = slot_id(&self.id, "enter");
        let action_id = slot_id(&self.id, "action");
        let close_id = slot_id(&self.id, "close");

        let card = div()
            .id(self.id)
            .occlude()
            .flex()
            .items_center()
            .justify_between()
            .w(px(364.0))
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .p_4()
            .rounded(theme.radius_lg())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .elevation_lg()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap_3()
                    .children(icon.map(|(ic, color)| {
                        div()
                            .mt_0p5()
                            .flex_shrink_0()
                            .child(Icon::new(ic).size(px(16.0)).color(color))
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap_0p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.popover_foreground)
                                    .child(self.title),
                            )
                            .children(self.description.map(|desc| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(desc)
                            })),
                    ),
            )
            .when_some(self.action, |this, act| {
                let cb = act.on_click;
                this.child(
                    div()
                        .id(action_id)
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .h(px(26.0))
                        .px_2p5()
                        .rounded(theme.radius_sm())
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .hover(|s| s.bg(theme.primary.opacity(0.9)))
                        .on_click(move |_ev, win, app| {
                            cb(win, app);
                            if let Some(ref close_cb) = close_after_action {
                                close_cb(win, app);
                            }
                        })
                        .child(act.label),
                )
            })
            .when_some(on_close, |this, cb| {
                this.child(
                    div()
                        .id(close_id)
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .size(px(22.0))
                        .rounded(theme.radius_sm())
                        .hover(|s| s.bg(theme.accent))
                        .on_click(move |_ev, window, app| cb(window, app))
                        .child(
                            Icon::new(Lucide::X)
                                .size(px(13.0))
                                .color(theme.muted_foreground),
                        ),
                )
            });

        let card = refine_style(card, &self.style);
        if motion::reduced_motion() {
            card.into_any_element()
        } else {
            card.with_animation(
                anim_id,
                Animation::new(motion::normal()).with_easing(motion::ease_out_cubic),
                |el, delta| el.opacity(delta),
            )
            .into_any_element()
        }
    }
}

/// Entity-isolated toast stack host (`R1` local invalidation without re-rendering window roots).
#[derive(Default)]
pub struct ToastHostView;

impl ToastHostView {
    pub fn register(cx: &mut Context<Self>) -> Self {
        ToastStore::register_host(cx.entity().downgrade(), cx);
        Self
    }
}

impl Render for ToastHostView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toasts = ToastStore::list(cx);
        if toasts.is_empty() {
            return div().into_any_element();
        }

        let compact = resolve_viewport(window, cx).class.is_compact();
        let corner = if compact {
            DockCorner::TopRight
        } else {
            DockCorner::BottomRight
        };
        let inset = if compact { px(12.0) } else { px(20.0) };

        let toaster_id: ElementId = "anthos_toaster".into();
        let stack = div()
            .id(slot_id(&toaster_id, "stack"))
            .flex()
            .flex_col()
            .gap_2()
            .on_hover(|hovered, _win, app| {
                ToastStore::set_hovered(*hovered, app);
            })
            .children(toasts.into_iter().map(move |t| {
                let tid = t.id;
                Toast::new(child_id(&toaster_id, "toast", tid as usize), t.title)
                    .variant(t.variant)
                    .when_some(t.description, |this, d| this.description(d))
                    .when_some(t.action, |this, a| this.action_data(a))
                    .on_close(move |_win, app| {
                        ToastStore::dismiss(tid, app);
                    })
            }));

        ViewportDock::new(corner, stack)
            .inset(inset)
            .priority(99)
            .into_any_element()
    }
}

/// Global floating Toaster portal mounting [`ToastHostView`] per window.
#[derive(IntoElement, Default)]
pub struct Toaster;

impl Toaster {
    pub fn new() -> Self {
        Self
    }
}

impl RenderOnce for Toaster {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let host = window.use_keyed_state("anthos_toaster_host_view", cx, |_, cx| {
            ToastHostView::register(cx)
        });
        host.into_any_element()
    }
}
