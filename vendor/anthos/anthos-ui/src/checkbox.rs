//! Checkbox matching `shadcn/ui` v4 (`registry/new-york-v4/ui/checkbox.tsx`).
//!
//! Upstream class spec:
//! `peer size-4 shrink-0 rounded-[4px] border border-input shadow-xs focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground dark:bg-input/30 dark:data-[state=checked]:bg-primary`

use std::sync::Arc;

use anthos_core::{
    is_focus_visible, motion, refine_style, ActiveTheme, ControlSize, Disableable,
    InteractionState, Selectable, Sizable, Space, StyledExt, WidgetStatus,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{slot_id, Controllable, TransitionExt};
use gpui::{
    accesskit, div, prelude::*, px, App, ClickEvent, ElementId, FocusHandle, IntoElement,
    KeyDownEvent, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CheckedState {
    #[default]
    Unchecked,
    Checked,
    Indeterminate,
}

impl From<bool> for CheckedState {
    fn from(b: bool) -> Self {
        if b {
            Self::Checked
        } else {
            Self::Unchecked
        }
    }
}

impl CheckedState {
    pub fn is_checked(&self) -> bool {
        matches!(self, Self::Checked)
    }

    pub fn is_indeterminate(&self) -> bool {
        matches!(self, Self::Indeterminate)
    }

    pub fn toggle(&self) -> Self {
        match self {
            Self::Unchecked => Self::Checked,
            Self::Checked => Self::Unchecked,
            Self::Indeterminate => Self::Checked,
        }
    }
}

#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    style: StyleRefinement,
    state: Option<CheckedState>,
    default_state: CheckedState,
    size: ControlSize,
    disabled: bool,
    label: Option<SharedString>,
    description: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_checked_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            state: None,
            default_state: CheckedState::Unchecked,
            size: ControlSize::Md,
            disabled: false,
            label: None,
            description: None,
            focus_handle: None,
            on_click: None,
            on_checked_change: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.state = Some(checked.into());
        self
    }

    pub fn default_checked(mut self, default_checked: bool) -> Self {
        self.default_state = default_checked.into();
        self
    }

    pub fn state(mut self, state: CheckedState) -> Self {
        self.state = Some(state);
        self
    }

    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        if indeterminate {
            self.state = Some(CheckedState::Indeterminate);
        }
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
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

    /// Unified alias for [`Checkbox::on_checked_change`].
    pub fn on_change(self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_checked_change(handler)
    }
}

impl Styled for Checkbox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Checkbox {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Checkbox {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Selectable for Checkbox {
    fn with_selected(self, selected: bool) -> Self {
        self.checked(selected)
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state_ctrl = Controllable::new(
            self.id.clone(),
            self.state,
            self.default_state,
            window,
            cx,
        );
        let resolved = state_ctrl.get();
        let next_checked = !resolved.is_checked();
        let next_state = CheckedState::from(next_checked);
        let setter = state_ctrl.setter();

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let is_active = resolved.is_checked() || resolved.is_indeterminate();
        let status = WidgetStatus::idle()
            .with_interaction(if self.disabled {
                InteractionState::Disabled
            } else {
                InteractionState::Idle
            })
            .selected(resolved.is_checked())
            .focused(is_focused);
        let target_t = if is_active { 1.0f32 } else { 0.0f32 };
        let base_bg = theme.input_surface();
        let active_bg = theme.primary;
        let base_border = theme.effective_border();
        let active_border = theme.primary;

        let (box_px, icon_px, label_px) = match self.size {
            ControlSize::Xs => (px(14.0), px(11.0), px(12.5)),
            ControlSize::Sm => (px(15.0), px(12.0), px(13.0)),
            ControlSize::Md => (px(16.0), px(13.0), px(14.0)),
            ControlSize::Lg => (px(18.0), px(14.5), px(15.0)),
        };

        let has_label_or_desc = self.label.is_some() || self.description.is_some();
        let box_id = slot_id(&self.id, "box");
        let box_anim_id = slot_id(&self.id, "box_anim");

        let box_el = div()
            .id(box_id)
            .flex()
            .items_center()
            .justify_center()
            .size(box_px)
            .rounded(theme.control_radius(theme.radius_xs()))
            .border_1()
            .elevation_xs()
            .focus_ring(&theme, status.focused)
            .flex_none()
            .when(has_label_or_desc, |this| this.mt(theme.space(Space::Xxs)))
            .when(!self.disabled && !is_active, |d| {
                d.hover(|s| s.border_color(theme.ring.opacity(0.65)))
            })
            .when(resolved.is_checked(), |d| {
                d.child(
                    Icon::new(Lucide::Check)
                        .size(icon_px)
                        .color(theme.primary_foreground),
                )
            })
            .when(resolved.is_indeterminate(), |d| {
                d.child(
                    Icon::new(Lucide::Minus)
                        .size(icon_px)
                        .color(theme.primary_foreground),
                )
            })
            .with_transition(box_anim_id, target_t, motion::fast(), move |d, t| {
                d.bg(motion::lerp_color(base_bg, active_bg, t))
                    .border_color(motion::lerp_color(base_border, active_border, t))
            });

        let on_change = self.on_checked_change;
        let on_click = self.on_click;

        let mut row = div()
            .id(self.id)
            .role(Role::CheckBox)
            .aria_toggled(match resolved {
                CheckedState::Checked => accesskit::Toggled::True,
                CheckedState::Unchecked => accesskit::Toggled::False,
                CheckedState::Indeterminate => accesskit::Toggled::Mixed,
            })
            .disabled_style(status.is_disabled());

        if self.disabled {
            row = row.cursor_not_allowed();
        } else {
            let set_k = setter.clone();
            let change_k = on_change.clone();
            let click_k = on_click.clone();
            row = row
                .track_focus(&focus)
                .on_key_down(move |ev: &KeyDownEvent, win, app| {
                    if ev.keystroke.key == "space" {
                        app.stop_propagation();
                        set_k(next_state, app);
                        if let Some(ref cb) = change_k {
                            cb(next_checked, win, app);
                        }
                        if let Some(ref click) = click_k {
                            click(&ClickEvent::default(), win, app);
                        }
                    }
                })
                .on_click(move |ev, win, app| {
                    setter(next_state, app);
                    if let Some(ref click) = on_click {
                        click(ev, win, app);
                    }
                    if let Some(ref cb) = on_change {
                        cb(next_checked, win, app);
                    }
                });
        }

        let built = if has_label_or_desc {
            row.flex()
                .min_w_0()
                .max_w_full()
                .items_start()
                .gap_3()
                .child(div().flex_shrink_0().child(box_el))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .when_some(self.label, |this, l| {
                            this.child(
                                div()
                                    .min_w_0()
                                    .text_size(label_px)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(l),
                            )
                        })
                        .when_some(self.description, |this, d| {
                            this.child(
                                div()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(d),
                            )
                        }),
                )
        } else {
            row.flex().items_center().child(box_el)
        };

        refine_style(built, &self.style)
    }
}
