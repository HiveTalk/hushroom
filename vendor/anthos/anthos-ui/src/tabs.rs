use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::{
    is_focus_visible, motion, refine_style, shadow_xs, ActiveTheme, ControlSize, Sizable,
    Space, StyledExt, WidgetStatus,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{slot_id, Controllable, TransitionExt};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, ElementId, FocusHandle, IntoElement,
    KeyDownEvent, ParentElement, Pixels, RenderOnce, Role, SharedString, StyleRefinement, Styled,
    Window,
};

#[derive(Default)]
struct TabsPillGeom {
    track_x: f32,
    rects: Vec<(f32, f32)>,
}

#[derive(Clone)]
pub struct TabTrigger {
    pub id: ElementId,
    pub value: SharedString,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub disabled: bool,
    pub is_active: bool,
}

impl TabTrigger {
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            is_active: false,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn active(mut self, is_active: bool) -> Self {
        self.is_active = is_active;
        self
    }
}

#[derive(IntoElement)]
pub struct TabsList {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    full_width: bool,
    tabs: Vec<TabTrigger>,
    selected: Option<usize>,
    default_selected: usize,
    value: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    on_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    on_value_change: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl TabsList {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            full_width: false,
            tabs: Vec::new(),
            selected: None,
            default_selected: 0,
            value: None,
            focus_handle: None,
            on_change: None,
            on_value_change: None,
        }
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Controlled active tab index (overrides per-tab `is_active` flags when set).
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    /// Initial active tab index when used uncontrolled.
    pub fn default_selected(mut self, index: usize) -> Self {
        self.default_selected = index;
        self
    }

    /// Controlled active tab by `TabTrigger::value`.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn on_value_change(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_value_change = Some(Arc::new(handler));
        self
    }

    pub fn tab(mut self, id: impl Into<ElementId>, label: impl Into<SharedString>, is_active: bool) -> Self {
        let l: SharedString = label.into();
        self.tabs.push(TabTrigger {
            id: id.into(),
            value: l.clone(),
            label: l,
            icon: None,
            disabled: false,
            is_active,
        });
        self
    }

    pub fn trigger(mut self, trigger: TabTrigger) -> Self {
        self.tabs.push(trigger);
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for TabsList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for TabsList {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for TabsList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let legacy_idx = self.tabs.iter().position(|t| t.is_active);
        let value_idx = self
            .value
            .as_ref()
            .and_then(|v| self.tabs.iter().position(|t| &t.value == v));
        let controlled_idx = self.selected.or(value_idx).or(legacy_idx);

        let sel_ctrl = Controllable::new(
            slot_id(&self.id, "selected"),
            controlled_idx,
            self.default_selected,
            window,
            cx,
        );
        let active_idx = Some(sel_ctrl.get()).filter(|&i| i < self.tabs.len());
        let num_tabs = self.tabs.len();
        let tab_disabled: Vec<bool> = self.tabs.iter().map(|t| t.disabled).collect();
        let tab_values: Vec<SharedString> = self.tabs.iter().map(|t| t.value.clone()).collect();

        let on_change = self.on_change.clone();
        let on_val_change = self.on_value_change.clone();
        let sel_setter = sel_ctrl.setter();
        let emit_select: Arc<dyn Fn(usize, &mut Window, &mut App) + 'static> = Arc::new(move |idx, win, app| {
            sel_setter(idx, app);
            if let Some(ref cb) = on_change {
                cb(idx, win, app);
            }
            if let Some(ref cb) = on_val_change
                && let Some(val) = tab_values.get(idx)
            {
                cb(val.clone(), win, app);
            }
        });

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let is_focused = is_focus_visible(&focus, window);

        let (px_pad, py_pad, font_px, icon_px) = match self.size {
            ControlSize::Xs => (px(8.0), px(2.0), px(12.0), px(12.0)),
            ControlSize::Sm => (px(10.0), px(3.0), px(13.0), px(13.0)),
            ControlSize::Md => (px(12.0), px(4.0), px(14.0), px(14.0)),
            ControlSize::Lg => (px(16.0), px(6.0), px(15.0), px(16.0)),
        };

        let outer_r = theme.control_radius(theme.radius_lg());
        let inner_r = theme.concentric_radius(outer_r, px(3.0));
        let full_width = self.full_width;
        let track_id = self.id.clone();

        let geom = window
            .use_keyed_state(slot_id(&track_id, "pill_geom"), cx, |_, _| {
                Rc::new(RefCell::new(TabsPillGeom::default()))
            })
            .read(cx)
            .clone();
        {
            let mut g = geom.borrow_mut();
            g.rects.resize(num_tabs, (0.0, 0.0));
        }
        let pill_target = active_idx
            .and_then(|i| geom.borrow().rects.get(i).copied())
            .filter(|&(_, w)| w > 0.5);
        let has_measured_pill = pill_target.is_some();

        let emit_k = emit_select.clone();
        let mut list_el = div()
            .id(self.id)
            .role(Role::TabList)
            .relative()
            .flex()
            .items_center()
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .when(full_width, |d| d.w_full())
            .bg(theme.muted)
            .p(px(3.0))
            .rounded(outer_r)
            .gap(theme.space(Space::Xxs))
            .focus_ring(&theme, is_focused)
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                if let Some(intent) = nav_key(&ev.keystroke.key, Orientation::Horizontal) {
                    if matches!(intent, NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last) {
                        if let Some(new_idx) = move_index(
                            active_idx,
                            num_tabs,
                            intent,
                            true,
                            |i| tab_disabled.get(i).copied().unwrap_or(false),
                        ) {
                            emit_k(new_idx, win, app);
                        }
                    }
                }
            });

        let geom_probe = geom.clone();
        list_el = list_el.child(
            canvas(
                move |bounds: Bounds<Pixels>, _, _| {
                    geom_probe.borrow_mut().track_x = f32::from(bounds.origin.x);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

        if let Some((target_x, target_w)) = pill_target {
            let pill = div()
                .id(slot_id(&track_id, "active_pill"))
                .absolute()
                .top(px(3.0))
                .bottom(px(3.0))
                .rounded(inner_r)
                .bg(theme.card_surface_bg())
                .when(theme.profile.shadow_strength() > 0.0, |d| {
                    d.shadow(shadow_xs())
                })
                .with_transition(
                    slot_id(&track_id, "pill_anim"),
                    (target_x, target_w),
                    motion::normal(),
                    |d, (x, w)| d.left(px(x)).w(px(w)),
                );
            list_el = list_el.child(pill);
        }

        let tabs = self.tabs;
        let track = list_el.children(tabs.into_iter().enumerate().map(|(idx, tab)| {
            let is_active = active_idx == Some(idx);
            let status = WidgetStatus::idle()
                .disabled(tab.disabled)
                .selected(is_active);
            let fg = if status.selected {
                theme.foreground
            } else {
                theme.muted_foreground
            };
            let change_fn = emit_select.clone();
            let geom_item = geom.clone();

            div()
                .id(tab.id)
                .role(Role::Tab)
                .aria_selected(status.selected)
                .relative()
                .flex()
                .when(full_width, |d| d.flex_1().min_w_0().justify_center())
                .when(!full_width, |d| d.flex_shrink_0())
                .whitespace_nowrap()
                .items_center()
                .gap(theme.space(Space::Xs))
                .px(px_pad)
                .py(py_pad)
                .rounded(inner_r)
                .when(status.selected && !has_measured_pill, |d| {
                    d.bg(theme.card_surface_bg()).elevation_xs()
                })
                .text_color(fg)
                .text_size(font_px)
                .font_weight(gpui::FontWeight::MEDIUM)
                .when(!status.is_disabled() && !status.selected, |d| {
                    d.hover(|s| s.text_color(theme.foreground))
                })
                .when(status.is_disabled(), |d| d.opacity(0.5).cursor_not_allowed())
                .when(!status.is_disabled(), |this| {
                    this.on_click(move |_ev, window, app| {
                        change_fn(idx, window, app);
                    })
                })
                .child(
                    canvas(
                        move |bounds: Bounds<Pixels>, _, _| {
                            let mut g = geom_item.borrow_mut();
                            let rx = (f32::from(bounds.origin.x) - g.track_x).max(0.0);
                            let rw = f32::from(bounds.size.width).max(0.0);
                            if idx < g.rects.len() {
                                g.rects[idx] = (rx, rw);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .when_some(tab.icon, |this, icon| {
                    this.child(Icon::new(icon).size(icon_px).color(fg))
                })
                .child(tab.label)
        }));

        // Wrap non-full-width tab tracks in a transparent flex row so Taffy sizes the pill
        // track to its exact intrinsic content width even inside block `div()` or `flex_col()` parents.
        if full_width {
            refine_style(track, &self.style).into_any_element()
        } else {
            refine_style(
                div()
                    .flex()
                    .items_center()
                    .self_start()
                    .max_w_full()
                    .child(track),
                &self.style,
            )
            .into_any_element()
        }
    }
}

/// Content panel associated with a tab.
#[derive(IntoElement)]
pub struct TabsContent {
    style: StyleRefinement,
    is_active: bool,
    children: Vec<AnyElement>,
}

impl TabsContent {
    pub fn new(is_active: bool) -> Self {
        Self {
            style: StyleRefinement::default(),
            is_active,
            children: Vec::new(),
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
        self
    }
}

impl Styled for TabsContent {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for TabsContent {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TabsContent {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        refine_style(
            div()
                .w_full()
                .mt_2()
                .when(self.is_active, |this| this.children(self.children)),
            &self.style,
        )
    }
}
