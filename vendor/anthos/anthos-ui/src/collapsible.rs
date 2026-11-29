//! Interactive component that smoothly expands and collapses a panel (`shadcn/ui` v4 `Collapsible`).
//!
//! Powered by [`anthos_primitives::Collapse`] for measured intrinsic height + opacity
//! animation and [`anthos_primitives::Controllable`] for controlled & uncontrolled state.

use std::sync::Arc;

use anthos_core::{is_focus_visible, refine_style, ActiveTheme, Disableable, StyledExt};
use anthos_primitives::{slot_id, Collapse, Controllable};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Collapsible {
    id: ElementId,
    open: Option<bool>,
    default_open: bool,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    trigger: Option<AnyElement>,
    leading: Option<AnyElement>,
    content: Option<AnyElement>,
    style: StyleRefinement,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Collapsible {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            open: None,
            default_open: false,
            disabled: false,
            focus_handle: None,
            trigger: None,
            leading: None,
            content: None,
            style: StyleRefinement::default(),
            on_open_change: None,
        }
    }

    /// Controlled open state.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Initial open state when uncontrolled.
    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// Optional always-visible content rendered between the trigger and the collapsible region
    /// (matches `shadcn/ui`'s starred-repositories showcase).
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Disableable for Collapsible {
    fn with_disabled(self, disabled: bool) -> Self {
        Collapsible::disabled(self, disabled)
    }
}

impl Styled for Collapsible {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Collapsible {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let emit_open = open_ctrl.emitter(self.on_open_change);

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let trigger_id = slot_id(&self.id, "trigger");
        let panel_id = slot_id(&self.id, "panel");
        let disabled = self.disabled;

        let root = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .disabled_style(disabled)
            .when_some(self.trigger, |d, trigger| {
                let emit_click = emit_open.clone();
                let emit_key = emit_open.clone();
                let mut trig_wrap = div()
                    .id(trigger_id)
                    .rounded(theme.radius_md())
                    .focus_ring(&theme, is_focused);

                if !disabled {
                    trig_wrap = trig_wrap
                        .track_focus(&focus)
                        .on_click(move |_, window, cx| {
                            emit_click(!is_open, window, cx);
                        })
                        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                            let k = ev.keystroke.key.as_str();
                            if k == "enter" || k == "space" {
                                cx.stop_propagation();
                                emit_key(!is_open, window, cx);
                            }
                        });
                } else {
                    trig_wrap = trig_wrap.cursor_not_allowed();
                }

                d.child(trig_wrap.child(trigger))
            })
            .children(self.leading)
            .child(Collapse::new(panel_id, is_open).child_opt(self.content));

        refine_style(root, &self.style)
    }
}
