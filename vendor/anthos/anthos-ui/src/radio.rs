use std::sync::Arc;
use anthos_core::{
    is_focus_visible, motion, refine_style, ActiveTheme, ControlSize, Disableable, Selectable,
    Sizable, StyledExt,
};
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{slot_id, Controllable, TransitionExt};
use gpui::{
    div, prelude::*, px, App, ElementId, FocusHandle, IntoElement, KeyDownEvent, RenderOnce,
    Role, SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct RadioItem {
    id: ElementId,
    style: StyleRefinement,
    value: SharedString,
    label: SharedString,
    description: Option<SharedString>,
    size: ControlSize,
    checked: bool,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_click: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
    on_select: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl RadioItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let l: SharedString = label.into();
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            value: l.clone(),
            label: l,
            description: None,
            size: ControlSize::Md,
            checked: false,
            disabled: false,
            focus_handle: None,
            on_click: None,
            on_select: None,
        }
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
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
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Styled for RadioItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for RadioItem {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for RadioItem {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Selectable for RadioItem {
    fn with_selected(self, selected: bool) -> Self {
        self.checked(selected)
    }
}

impl RenderOnce for RadioItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let is_focused = self
            .focus_handle
            .as_ref()
            .map_or(false, |h| is_focus_visible(h, window));

        let base_border = theme.border;
        let active_border = theme.primary;
        let ring_id = slot_id(&self.id, "ring");
        let ring_anim_id = slot_id(&self.id, "ring_anim");

        let (ring_px, dot_px, label_px) = match self.size {
            ControlSize::Xs => (px(14.0), px(6.0), px(12.5)),
            ControlSize::Sm => (px(15.0), px(7.0), px(13.0)),
            ControlSize::Md => (px(16.0), px(8.0), px(14.0)),
            ControlSize::Lg => (px(18.0), px(9.0), px(15.0)),
        };

        let pill_r = theme.radius_full();
        let primary_color = theme.primary;
        let on_click_fn = self.on_click;
        let on_select_fn = self.on_select;

        let root = div()
            .id(self.id)
            .role(Role::RadioButton)
            .aria_selected(self.checked)
            .flex()
            .items_start()
            .gap_3()
            .when_some(self.focus_handle, |this, h| this.track_focus(&h))
            .when(self.disabled, |this| this.opacity(0.5).cursor_not_allowed())
            .when(!self.disabled, |this| {
                this.hover(|s| s.opacity(0.92))
                    .on_click(move |ev, win, app| {
                    if let Some(ref click) = on_click_fn {
                        click(ev, win, app);
                    }
                    if let Some(ref select) = on_select_fn {
                        select(win, app);
                    }
                })
            })
            .child(
                div()
                    .id(ring_id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .size(ring_px)
                    .rounded(pill_r)
                    .border_1()
                    .bg(theme.input_surface())
                    .elevation_xs()
                    .mt(px(2.0))
                    .focus_ring(&theme, is_focused)
                    .with_transition(
                        ring_anim_id,
                        if self.checked { 1.0f32 } else { 0.0f32 },
                        motion::fast(),
                        move |d, t| {
                            let dot_cur = motion::lerp(0.0, f32::from(dot_px), t);
                            d.border_color(motion::lerp_color(base_border, active_border, t))
                                .when(t > 0.05, |d| {
                                    d.child(
                                        div()
                                            .size(px(dot_cur))
                                            .rounded(pill_r)
                                            .bg(primary_color.opacity(t)),
                                    )
                                })
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(label_px)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(self.label),
                    )
                    .children(self.description.map(|desc| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(desc)
                    })),
            );

        refine_style(root, &self.style)
    }
}

/// A group of mutually exclusive radio choices with roving focus and arrow-key navigation.
#[derive(IntoElement)]
pub struct RadioGroup {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    disabled: bool,
    value: Option<SharedString>,
    default_value: Option<SharedString>,
    items: Vec<RadioItem>,
    orientation: Orientation,
    focus_handle: Option<FocusHandle>,
    on_change: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl RadioGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            disabled: false,
            value: None,
            default_value: None,
            items: Vec::new(),
            orientation: Orientation::Vertical,
            focus_handle: None,
            on_change: None,
        }
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Initial selection when used uncontrolled.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = Some(value.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn item(mut self, item: RadioItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for RadioGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for RadioGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for RadioGroup {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for RadioGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let orientation = self.orientation;
        let ctrl = Controllable::new(
            slot_id(&self.id, "value"),
            self.value,
            self.default_value.unwrap_or_default(),
            window,
            cx,
        );
        let selected_val = Some(ctrl.get()).filter(|s| !s.is_empty());
        let emit = ctrl.emitter(self.on_change);
        let group_disabled = self.disabled;
        let group_size = self.size;
        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });

        let current_idx = selected_val.as_ref().and_then(|v| {
            self.items.iter().position(|item| &item.value == v)
        });

        let item_values: Vec<SharedString> = self.items.iter().map(|it| it.value.clone()).collect();
        let item_disabled: Vec<bool> = self
            .items
            .iter()
            .map(|it| group_disabled || it.disabled)
            .collect();
        let num_items = self.items.len();

        let emit_k = emit.clone();
        let mut group = div()
            .id(self.id)
            .role(Role::RadioGroup)
            .track_focus(&focus)
            .when(!group_disabled, |d| {
                d.on_key_down(move |ev: &KeyDownEvent, win, app| {
                    if let Some(intent) = nav_key(&ev.keystroke.key, orientation) {
                        if matches!(intent, NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last) {
                            if let Some(new_idx) = move_index(
                                current_idx,
                                num_items,
                                intent,
                                true,
                                |i| item_disabled.get(i).copied().unwrap_or(false),
                            ) {
                                if let Some(val) = item_values.get(new_idx) {
                                    emit_k(val.clone(), win, app);
                                }
                            }
                        }
                    }
                })
            });

        match orientation {
            Orientation::Vertical => {
                group = group.flex().flex_col().gap_3();
            }
            Orientation::Horizontal | Orientation::Both => {
                group = group.flex().flex_row().items_center().gap_4();
            }
        }

        let rendered_items: Vec<_> = self
            .items
            .into_iter()
            .map(|mut item| {
                item.size = group_size;
                if group_disabled {
                    item.disabled = true;
                }
                if let Some(ref current) = selected_val {
                    item.checked = &item.value == current;
                }
                if !group_disabled {
                    let cb = emit.clone();
                    let v = item.value.clone();
                    item = item.on_select(move |win, app| {
                        cb(v.clone(), win, app);
                    });
                }
                item
            })
            .collect();

        refine_style(group.children(rendered_items), &self.style)
    }
}
