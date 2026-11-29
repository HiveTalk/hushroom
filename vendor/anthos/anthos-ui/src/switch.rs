//! Switch matching `shadcn/ui` v4 (`registry/new-york-v4/ui/switch.tsx`).
//!
//! Upstream class spec:
//! - Track: `inline-flex shrink-0 items-center rounded-full border border-transparent shadow-xs focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 data-[size=default]:h-[1.15rem] data-[size=default]:w-8 data-[state=checked]:bg-primary data-[state=unchecked]:bg-input dark:data-[state=unchecked]:bg-input/80`
//! - Thumb: `pointer-events-none block rounded-full bg-background size-4 data-[state=checked]:translate-x-[calc(100%-2px)] data-[state=unchecked]:translate-x-0 dark:data-[state=checked]:bg-primary-foreground dark:data-[state=unchecked]:bg-foreground`

use std::sync::Arc;

use anthos_core::{
    is_focus_visible, motion, refine_style, ActiveTheme, ControlSize, Disableable,
    InteractionState, Selectable, Sizable, StyledExt, WidgetStatus,
};
use anthos_primitives::{slot_id, Controllable, TransitionExt};
use gpui::{
    accesskit, div, prelude::*, px, App, ClickEvent, ElementId, FocusHandle, IntoElement,
    KeyDownEvent, RenderOnce, Role, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SwitchSize {
    #[default]
    Default,
    Sm,
}

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    style: StyleRefinement,
    checked: Option<bool>,
    default_checked: bool,
    size: SwitchSize,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_checked_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            checked: None,
            default_checked: false,
            size: SwitchSize::Default,
            disabled: false,
            focus_handle: None,
            on_click: None,
            on_checked_change: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn default_checked(mut self, default_checked: bool) -> Self {
        self.default_checked = default_checked;
        self
    }

    pub fn size(mut self, size: SwitchSize) -> Self {
        self.size = size;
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

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }

    pub fn on_checked_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_checked_change = Some(Arc::new(handler));
        self
    }

    /// Unified alias for [`Switch::on_checked_change`].
    pub fn on_change(self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_checked_change(handler)
    }
}

impl Styled for Switch {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Switch {
    fn with_control_size(self, size: ControlSize) -> Self {
        match size {
            ControlSize::Xs | ControlSize::Sm => self.size(SwitchSize::Sm),
            ControlSize::Md | ControlSize::Lg => self.size(SwitchSize::Default),
        }
    }
}

impl Disableable for Switch {
    fn with_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl Selectable for Switch {
    fn with_selected(self, selected: bool) -> Self {
        self.checked(selected)
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            self.id.clone(),
            self.checked,
            self.default_checked,
            window,
            cx,
        );
        let is_checked = state.get();
        let emit = state.emitter(self.on_checked_change);

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let (track_w, track_h, thumb_d, travel) = match self.size {
            SwitchSize::Default => (px(32.0), px(18.5), px(16.0), 12.0f32),
            SwitchSize::Sm => (px(24.0), px(14.0), px(12.0), 8.0f32),
        };

        let checked_track_bg = theme.primary;
        let unchecked_track_bg = theme.switch_unchecked_track();
        let checked_thumb_bg = theme.switch_thumb(true);
        let unchecked_thumb_bg = theme.switch_thumb(false);

        let status = WidgetStatus::idle()
            .with_interaction(if self.disabled {
                InteractionState::Disabled
            } else {
                InteractionState::Idle
            })
            .selected(is_checked)
            .focused(is_focused);

        let dur = motion::switch_toggle();
        let target_t = if status.selected { 1.0f32 } else { 0.0f32 };
        let switch_id = self.id.clone();
        let pill_r = theme.radius_full();
        let mut outer = div()
            .id(self.id)
            .role(Role::Switch)
            .aria_toggled(if status.selected {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(pill_r)
            .focus_ring(&theme, status.focused)
            .disabled_style(status.is_disabled());

        if self.disabled {
            outer = outer.cursor_not_allowed();
        } else {
            let next_val = !is_checked;
            let on_click_legacy = self.on_click.clone();
            let emit_click = emit.clone();
            let on_key_legacy = self.on_click;

            outer = outer
                .track_focus(&focus)
                .hover(|s| s.opacity(0.92))
                .on_mouse_down(gpui::MouseButton::Left, |_, win, _| {
                    win.prevent_default();
                })
                .on_click(move |ev, win, app| {
                    emit_click(next_val, win, app);
                    if let Some(ref cb) = on_click_legacy {
                        cb(ev, win, app);
                    }
                })
                .on_key_down(move |ev: &KeyDownEvent, win, app| {
                    let k = ev.keystroke.key.as_str();
                    if k == "space" || k == "enter" {
                        app.stop_propagation();
                        emit(next_val, win, app);
                        if let Some(ref cb) = on_key_legacy {
                            cb(&ClickEvent::default(), win, app);
                        }
                    }
                });
        }

        let visual_id = slot_id(&switch_id, "visual");
        let anim_id = slot_id(&switch_id, "glide");
        let visual = div()
            .id(visual_id)
            .flex()
            .flex_shrink_0()
            .items_center()
            .w(track_w)
            .h(track_h)
            .px(px(1.0))
            .rounded(pill_r)
            .border_1()
            .border_color(gpui::transparent_black())
            .elevation_xs()
            .with_eased_transition(
                anim_id,
                target_t,
                dur,
                motion::ease_in_out_cubic,
                move |el, t| {
                    let x = motion::lerp(0.0, travel, t);
                    let cur_track = motion::lerp_color(unchecked_track_bg, checked_track_bg, t);
                    let cur_thumb = motion::lerp_color(unchecked_thumb_bg, checked_thumb_bg, t);
                    el.bg(cur_track).child(
                        div()
                            .size(thumb_d)
                            .rounded(pill_r)
                            .bg(cur_thumb)
                            .elevation_xs()
                            .ml(px(x)),
                    )
                },
            );

        refine_style(outer.child(visual), &self.style)
    }
}
