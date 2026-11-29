use std::sync::Arc;
use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// An accessible one-time password / PIN code input component.
#[derive(IntoElement)]
pub struct InputOtp {
    id: ElementId,
    style: StyleRefinement,
    value: SharedString,
    length: usize,
    size: ControlSize,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
    children: Vec<AnyElement>,
}

impl InputOtp {
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>, length: usize) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            value: value.into(),
            length,
            size: ControlSize::Md,
            disabled: false,
            focus_handle: None,
            on_change: None,
            children: Vec::new(),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for InputOtp {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for InputOtp {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for InputOtp {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for InputOtp {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let controlled = self.on_change.is_some().then(|| self.value.clone());
        let val_ctrl = anthos_primitives::Controllable::new(
            anthos_primitives::slot_id(&self.id, "val"),
            controlled,
            self.value,
            window,
            cx,
        );
        let cur_val = val_ctrl.get();
        let val_emit = val_ctrl.emitter(self.on_change);
        let value_str = cur_val.to_string();
        let length = self.length;

        let focus_handle = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(anthos_primitives::slot_id(&self.id, "focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone()
        });

        let is_focused = focus_handle.is_focused(window);
        let click_focus = focus_handle.clone();

        let disabled = self.disabled;
        let root = div()
            .id(self.id)
            .when(!disabled, |d| {
                d.track_focus(&focus_handle)
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        window.focus(&click_focus, cx);
                    })
                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                        let key = ev.keystroke.key.as_str();
                        let cur_chars = cur_val.chars().count();
                        if key.len() == 1 && key.chars().all(|c| c.is_ascii_digit()) {
                            if cur_chars < length {
                                cx.stop_propagation();
                                let mut new_str = cur_val.to_string();
                                new_str.push_str(key);
                                val_emit(new_str.into(), window, cx);
                            }
                        } else if key == "backspace" {
                            if cur_chars > 0 {
                                cx.stop_propagation();
                                let mut new_str = cur_val.to_string();
                                new_str.pop();
                                val_emit(new_str.into(), window, cx);
                            }
                        }
                    })
            })
            .flex()
            .items_center()
            .gap_2();

        let root = if !self.children.is_empty() {
            root.children(self.children)
        } else {
            let half = self.length / 2;
            let group1_chars = value_str.chars().take(half).collect::<Vec<_>>();
            let group2_chars = value_str.chars().skip(half).take(self.length - half).collect::<Vec<_>>();
            let char_count = value_str.chars().count();

            // Un-highlight all slots once all digits are filled; highlight the next empty slot otherwise.
            let active_idx = if is_focused && char_count < self.length {
                char_count
            } else {
                usize::MAX
            };

            let slot_sz = self.size;
            root.child(
                InputOtpGroup::new()
                    .with_control_size(slot_sz)
                    .slots(half, &group1_chars, 0, active_idx),
            )
            .child(InputOtpSeparator::new())
            .child(
                InputOtpGroup::new()
                    .with_control_size(slot_sz)
                    .slots(self.length - half, &group2_chars, half, active_idx),
            )
        };

        refine_style(root.disabled_style(self.disabled), &self.style)
    }
}

/// A group of connected OTP slots with merged internal borders.
#[derive(IntoElement, Default)]
pub struct InputOtpGroup {
    style: StyleRefinement,
    size: ControlSize,
    children: Vec<AnyElement>,
}

impl InputOtpGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn slots(
        mut self,
        count: usize,
        chars: &[char],
        start_idx: usize,
        active_idx: usize,
    ) -> Self {
        for i in 0..count {
            let slot_idx = start_idx + i;
            let ch = chars.get(i).copied();
            let is_active = slot_idx == active_idx;
            let is_first = i == 0;
            let is_last = i == count - 1;

            self.children.push(
                InputOtpSlot::new(ch, is_active, is_first, is_last)
                    .with_control_size(self.size)
                    .into_any_element(),
            );
        }
        self
    }
}

impl Styled for InputOtpGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for InputOtpGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for InputOtpGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        refine_style(
            div().flex().items_center().children(self.children),
            &self.style,
        )
    }
}

/// A single OTP digit box.
#[derive(IntoElement)]
pub struct InputOtpSlot {
    style: StyleRefinement,
    size: ControlSize,
    char: Option<char>,
    is_active: bool,
    is_first: bool,
    is_last: bool,
}

impl InputOtpSlot {
    pub fn new(char: Option<char>, is_active: bool, is_first: bool, is_last: bool) -> Self {
        Self {
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            char,
            is_active,
            is_first,
            is_last,
        }
    }
}

impl Styled for InputOtpSlot {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for InputOtpSlot {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for InputOtpSlot {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let box_sz = px(self.size.height_px());

        let mut slot = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(box_sz)
            .border_t_1()
            .border_b_1()
            .border_r_1()
            .border_color(theme.input)
            .bg(theme.background)
            .text_size(px(self.size.font_px()))
            .text_color(theme.foreground);

        let r = theme.radius_md();
        if self.is_first {
            slot = slot.rounded_tl(r).rounded_bl(r).border_l_1();
        }
        if self.is_last {
            slot = slot.rounded_tr(r).rounded_br(r);
        }

        if self.is_active {
            slot = slot.border_color(theme.ring).elevation_xs();
        }

        if let Some(ch) = self.char {
            slot = slot.child(ch.to_string());
        } else if self.is_active {
            slot = slot.child(div().w(px(1.5)).h_4().bg(theme.foreground));
        }

        refine_style(slot, &self.style)
    }
}

/// A separator (dash) between OTP groups.
#[derive(IntoElement, Default)]
pub struct InputOtpSeparator {
    style: StyleRefinement,
}

impl InputOtpSeparator {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Styled for InputOtpSeparator {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for InputOtpSeparator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        refine_style(
            div()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(Icon::new(Lucide::Minus).size(px(14.0))),
            &self.style,
        )
    }
}
